//! AI 擂台选手「Hermes」（id: `ai-hermes`（旧名 `lab-hermes`））第二轮：纵深防御 + 双翼极边钳击 + 机动预备队。
//!
//! 结构：
//! 1. **大本营刺猬阵**：2 个连叠在大本营格上 + 6 个连占满大本营 6 个邻格（隔一格一个展开连的空间留给自己人
//!    当预备队的反夹击位），全部挖壕固守；敌人必须先啃掉外圈才能碰到大本营，中央炮群同时覆盖大本营与战线。
//! 2. **方格控制区战线**：全正面（含两翼走廊）每隔一行放一个步兵连守在 `hq_col + 16` 列，停满 4 回合自动展开：
//!    中间空格同时在两个连的控制区里（敌军挪一格要 12 点进度）、挨两边直射并被减速，被打掉的哨位由预备队补上。
//!    用 32 个连封住 64 行，省下的兵力全部变成机动预备队和偷袭队。
//! 3. **双翼极边钳击（胜负手）**：35% 步兵分成南北两翼，沿地图最外侧航道（离边 2 行）绕过敌军视野到敌方
//!    大本营左右 12 格处集结（正好在对方视野外），敌方大本营空虚/守军单薄时抢先直接夺城，否则两翼会齐后
//!    按“多方向夹击”分配攻击位：先清掉大本营周围守军，再占大本营格；夺城后留 2 个连死钉在大本营上，
//!    其余占住大本营邻格当盾牌并围杀回援之敌，死守 96 回合。
//! 4. **机动预备队**：12 个步兵分成北/中/南三个待命点（战线后 5 列），战线缺口立即填补、正面被啃就侧击夹击
//!    来犯之敌；敌军绕后/逼近大本营时全员回援，优势时主动围杀、劣势时退守大本营二环刺猬阵。
//! 5. **炮兵**：20 门炮在战线后 9 格错列（一格一炮），同时覆盖战线与大本营；逐门核算预期杀伤，优先敌炮兵、
//!    大本营附近之敌、正在与我方交战的格子，首轮命中额外加权（压制+拆壕），无敌可打回炮位展开。
//! 6. **迷雾记忆**：记住最近 70 回合见过的敌军（兵种/兵力/位置），用于后勤判断、判断敌方大本营是否空城
//!    （按公开编制推算未现身的敌方步兵数）；调兵按记忆里的位置走，不依赖隐藏信息。

use crate::arena::vision_mask;
use crate::engine::*;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};

pub const ID: &str = "ai-hermes";
/// 写这个 AI 的模型。
pub const MODEL: &str = "DeepSeek V4.1 Flash";
pub const NAME: &str = "ai-hermes（DeepSeek V4.1 Flash）";

/// 情报（记忆）保留回合数。
const INTEL_TTL: i32 = 70;
/// 大本营防卫圈的警戒半径。
const HQ_ALERT: i32 = 22;
/// 战线在大本营前方多少列。
const LINE_AHEAD: i32 = 16;
/// 线路与炮兵阵地的间隔列数。
const ART_COL_OFF: i32 = 6;
/// 两翼集结点离敌方大本营多少行（对方视野 10 格，留 2 格余量）。
const STAGE_DIST: i32 = 12;
/// 集结点等待最多回合。
const STAGE_WAIT: i32 = 22;
/// 偷袭队占步兵的比例。
const RAID_SHARE: f64 = 0.22;
/// 正面哨位提前多少格换航点。
const WP_NEAR: f64 = 0.62;
/// 炮击目标格附近己方大本营加权半径。
const GUN_HQ_R: i32 = 13;
const MAX_PATH_EXPANSIONS: usize = 20_000;
const LARGE_BATTLE_PATH_BUDGET: usize = 160_000;

fn casualties(atk: f64, def: f64) -> f64 {
    if atk <= 0.0 {
        return 0.0;
    }
    let raw = if atk <= def { f64::max(1.5, atk * 0.14) } else { f64::max(1.5, def * 0.14 + (atk - def) * 0.38) };
    raw * LETHALITY_FACTOR
}

fn ratio(u: &Unit) -> f64 {
    f64::max(0.25, u.strength / tpl(u.kind).max_strength)
}

fn ranged_ratio(u: &Unit) -> f64 {
    f64::max(0.30, u.strength / tpl(u.kind).max_strength)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    March,
    Stage,
    Fight,
}

struct Wing {
    ids: Vec<String>,
    phase: Phase,
    wp: Vec<Axial>,
    wp_idx: usize,
    wp_since: i32,
    stage_tick: i32,
}

struct Slot {
    pos: Axial,
    owner: Option<String>,
}

#[derive(Clone, Copy)]
struct Rec {
    pos: Axial,
    strength: f64,
    tick: i32,
}

#[derive(Default)]
pub struct Ai {
    formed: bool,
    fwd: i32,
    my_hq: Axial,
    foe_hq: Axial,
    line_col: i32,
    slots: Vec<Slot>,
    ring: Vec<(Axial, String)>,
    garrison: Vec<String>,
    reserve: Vec<String>,
    wings: Vec<Wing>,
    gun_posts: HashMap<String, Axial>,
    intel: BTreeMap<String, Rec>,
    ever_seen_inf: HashSet<String>,
    known_dug: Vec<[i32; 6]>,
    known_cols: i32,
    known_rows: i32,
    last_dest: HashMap<String, (Axial, i32)>,
    astar: AStar,
    last_contact_tick: i32,
    quiet_ticks: i32,
    last_seen_tick: i32,
    last_far_seen: i32,
}

struct Grid {
    cols: i32,
    rows: i32,
}

impl Grid {
    #[inline]
    fn cell(&self, a: Axial) -> Option<usize> {
        let (c, r) = axial_to_offset(a);
        if c < 0 || r < 0 || c >= self.cols || r >= self.rows {
            None
        } else {
            Some((r * self.cols + c) as usize)
        }
    }
    #[inline]
    fn inside(&self, a: Axial) -> bool {
        self.cell(a).is_some()
    }
}

impl Ai {
    pub fn new() -> Ai {
        Ai::default()
    }

    fn line_col_distance(&self) -> i32 {
        (self.line_col - axial_to_offset(self.my_hq).0).abs()
    }

    /// 能看见的敌军是否全部压在我方战线附近（没有敌军在远处/后方的迹象）
    fn quiet_from_far_ok(&self, w: &World, me: Faction) -> bool {
        w.units.iter().filter(|u| u.faction != me && u.strength > 0.0).all(|u| {
            let (uc, _) = axial_to_offset(u.pos);
            let rel = self.fwd * (uc - self.line_col);
            (-12..=14).contains(&rel)
        })
    }

    fn form(&mut self, w: &World, me: Faction) {
        self.formed = true;
        let fwd = if me == Faction::Blue { 1 } else { -1 };
        self.fwd = fwd;
        self.my_hq = headquarters(w.cols, w.rows, me);
        self.foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let (hq_col, hq_row) = axial_to_offset(self.my_hq);
        let (fq_col, fq_row) = axial_to_offset(self.foe_hq);
        let ahead = if w.cols >= 40 { LINE_AHEAD } else { (w.cols / 5).max(4) };
        self.line_col = (hq_col + fwd * ahead).clamp(3, w.cols - 4);

        let mut inf: Vec<usize> = (0..w.units.len())
            .filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry)
            .collect();
        let n = inf.len();

        // ---- 大本营守军：最近 2 个叠在大本营格上
        inf.sort_by_key(|&i| (hex_distance(w.units[i].pos, self.my_hq), w.units[i].id.clone()));
        let gar_n = if n >= 16 { 2 } else { 1 }.min(n);
        self.garrison = inf.drain(..gar_n).map(|i| w.units[i].id.clone()).collect();

        // ---- 大本营外圈 6 个邻格各 1 个连（刺猬环）
        if n >= 16 {
            let mut posts: Vec<Axial> = self.my_hq.neighbors().into_iter().filter(|&b| {
                let (c, r) = axial_to_offset(b);
                c >= 0 && r >= 0 && c < w.cols && r < w.rows
            }).collect();
            posts.sort_by_key(|&p| (axial_to_offset(p).1, axial_to_offset(p).0));
            for p in posts {
                if inf.is_empty() {
                    break;
                }
                let k = (0..inf.len()).min_by_key(|&k| (hex_distance(w.units[inf[k]].pos, p), w.units[inf[k]].id.clone())).unwrap();
                let i = inf.remove(k);
                self.ring.push((p, w.units[i].id.clone()));
            }
        }

        // ---- 正面哨位：中央连续实线（无缝隙可穿）+ 两翼走廊 4 个控制区哨兵
        let half = if w.rows >= 56 { 21 } else { w.rows / 3 };
        let top = (hq_row - half).clamp(1, w.rows - 2);
        let bottom = (hq_row + half).clamp(top, w.rows - 2);
        let mut central: Vec<i32> = (top..=bottom).collect();
        let picket_rows: Vec<i32> = vec![2.min(w.rows - 1), 6.min(w.rows - 1), (w.rows - 7).max(0), (w.rows - 3).max(0)];
        for &r in &picket_rows {
            if !central.contains(&r) {
                central.push(r);
            }
        }
        central.sort_unstable();
        central.dedup();
        let slot_count = central.len().min(inf.len().saturating_sub(4));

        // ---- 双翼偷袭队：从剩余步兵里挑离南北边缘最近的
        inf.sort_by_key(|&i| (axial_to_offset(w.units[i].pos).1, w.units[i].id.clone()));
        let raid_want = if n >= 40 {
            (((n as f64 * RAID_SHARE) as usize) / 2 * 2).max(8).min(18)
        } else if n >= 12 {
            ((n / 5) / 2 * 2).max(2)
        } else {
            0
        };
        let per_wing = (raid_want / 2).min(inf.len() / 3);
        let lane_row = if w.rows > 12 { 2 } else { 0 };
        let lane_row_s = if w.rows > 12 { w.rows - 3 } else { w.rows - 1 };
        let north_ids: Vec<String> = inf.drain(..per_wing.min(inf.len())).map(|i| w.units[i].id.clone()).collect();
        let south_ids: Vec<String> = {
            let take = per_wing.min(inf.len());
            let at = inf.len() - take;
            inf.drain(at..).map(|i| w.units[i].id.clone()).collect()
        };
        let stage_col = (fq_col - fwd * 2).clamp(2, w.cols - 3);
        let stage_row_n = (fq_row - STAGE_DIST).clamp(1, w.rows - 2);
        let stage_row_s = (fq_row + STAGE_DIST).clamp(1, w.rows - 2);
        for (ids, lane, srow) in [
            (north_ids, lane_row, stage_row_n),
            (south_ids, lane_row_s, stage_row_s),
        ] {
            if ids.is_empty() {
                continue;
            }
            let stage = offset_to_axial(stage_col, srow);
            let lane_pt = offset_to_axial(fq_col, lane);
            let wps = vec![lane_pt, stage];
            self.wings.push(Wing { ids, phase: Phase::March, wp: wps, wp_idx: 0, wp_since: w.tick, stage_tick: 0 });
        }

        // 配哨位：两翼走廊哨兵用最靠边的 4 个，其余按行就近排进中央实线
        let mut pool: Vec<usize> = inf;
        let mut assigned: Vec<Option<String>> = vec![None; central.len()];
        for &pr in &picket_rows {
            if let Some(k) = central.iter().position(|&r| r == pr) {
                if assigned[k].is_some() || pool.is_empty() {
                    continue;
                }
                let j = (0..pool.len()).min_by_key(|&j| (axial_to_offset(w.units[pool[j]].pos).1 - pr).abs()).unwrap();
                assigned[k] = Some(w.units[pool[j]].id.clone());
                pool.remove(j);
            }
        }
        for k in 0..central.len() {
            if assigned[k].is_some() || pool.is_empty() {
                continue;
            }
            let target_row = central[k];
            let j = (0..pool.len()).min_by_key(|&j| {
                let dr = (axial_to_offset(w.units[pool[j]].pos).1 - target_row).abs();
                (dr, w.units[pool[j]].id.clone())
            }).unwrap();
            assigned[k] = Some(w.units[pool[j]].id.clone());
            pool.remove(j);
        }
        let _ = slot_count;
        for (k, row) in central.iter().enumerate() {
            self.slots.push(Slot { pos: offset_to_axial(self.line_col, *row), owner: assigned[k].clone() });
        }
        for i in pool {
            self.reserve.push(w.units[i].id.clone());
        }

        // ---- 炮兵阵位：大本营后方偏前 6 列，一格一炮，覆盖战线（列差 10）与大本营（列差 6~7）
        let mut guns: Vec<usize> = (0..w.units.len())
            .filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery)
            .collect();
        guns.sort_by_key(|&i| (axial_to_offset(w.units[i].pos).1, w.units[i].id.clone()));
        let gn = guns.len();
        let base_c = (hq_col + fwd * ART_COL_OFF).clamp(2, w.cols - 3);
        let start_row = hq_row - gn as i32 / 2;
        for (k, i) in guns.into_iter().enumerate() {
            let row = (start_row + k as i32).clamp(1, w.rows - 2);
            let col = if k % 2 == 0 { base_c } else { (base_c + fwd).clamp(2, w.cols - 3) };
            self.gun_posts.insert(w.units[i].id.clone(), offset_to_axial(col, row));
        }
    }

    pub fn plan(&mut self, w: &World, me: Faction) -> Vec<Order> {
        let g = Grid { cols: w.cols, rows: w.rows };
        let n = (w.cols * w.rows) as usize;
        if !self.formed {
            self.form(w, me);
        }
        let fwd = self.fwd;
        let my_hq = self.my_hq;
        let foe_hq = self.foe_hq;
        let (hq_col, hq_row) = axial_to_offset(my_hq);

        // ---- 占位统计
        let mut own_cnt = vec![0i32; n];
        let mut foe_cnt = vec![0i32; n];
        let mut foe_units: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut own_idx: HashMap<&str, usize> = HashMap::new();
        for (i, u) in w.units.iter().enumerate() {
            if u.strength <= 0.0 {
                continue;
            }
            let Some(c) = g.cell(u.pos) else { continue };
            if u.faction == me {
                own_cnt[c] += 1;
                own_idx.insert(u.id.as_str(), i);
            } else {
                foe_cnt[c] += 1;
                foe_units.entry(c).or_default().push(i);
            }
        }

        // ---- 视野、工事记忆、敌情记忆
        if self.known_dug.len() != n || self.known_cols != w.cols || self.known_rows != w.rows {
            self.known_dug = vec![[0; 6]; n];
            self.known_cols = w.cols;
            self.known_rows = w.rows;
        }
        let seen = vision_mask(
            w.cols,
            w.rows,
            w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).map(|u| u.pos),
            VISION_RANGE,
        );
        for c in 0..n {
            if seen[c] {
                self.known_dug[c] = w.tiles[c].dug;
            }
        }
        let in_sight = |a: Axial| g.cell(a).is_some_and(|c| seen[c]);
        let mut visible_ids: HashSet<&str> = HashSet::new();
        for u in w.units.iter().filter(|u| u.faction != me && u.strength > 0.0) {
            visible_ids.insert(u.id.as_str());
            self.last_seen_tick = w.tick;
            {
                let (uc, _) = axial_to_offset(u.pos);
                let rel = self.fwd * (uc - self.line_col);
                if !(-12..=14).contains(&rel) {
                    self.last_far_seen = w.tick;
                }
            }
            if u.kind == UnitKind::Infantry {
                self.ever_seen_inf.insert(u.id.clone());
            }
            self.intel.insert(u.id.clone(), Rec { pos: u.pos, strength: u.strength, tick: w.tick });
        }
        self.intel.retain(|id, rec| visible_ids.contains(id.as_str()) || (!in_sight(rec.pos) && w.tick - rec.tick <= INTEL_TTL));

        // ---- 清理阵亡的编组 id
        self.garrison.retain(|id| own_idx.contains_key(id.as_str()));
        self.reserve.retain(|id| own_idx.contains_key(id.as_str()));
        self.ring.retain(|(_, id)| own_idx.contains_key(id.as_str()));
        self.gun_posts.retain(|id, _| own_idx.contains_key(id.as_str()));
        for s in self.slots.iter_mut() {
            if s.owner.as_ref().is_some_and(|id| !own_idx.contains_key(id.as_str())) {
                s.owner = None;
            }
        }
        for wg in self.wings.iter_mut() {
            wg.ids.retain(|id| own_idx.contains_key(id.as_str()));
        }

        let own_total = own_idx.len();
        let path_limit = if w.per_side_count() > 250 {
            (LARGE_BATTLE_PATH_BUDGET / own_total.max(1)).min(MAX_PATH_EXPANSIONS)
        } else {
            MAX_PATH_EXPANSIONS
        };
        self.astar.begin_turn(&g, &own_cnt, &foe_cnt, path_limit);

        let mut orders: Vec<Order> = Vec::new();
        let mut decided = vec![false; w.units.len()];

        // 可见敌格
        let mut foe_hexes: Vec<Axial> = foe_units.values().map(|v| w.units[v[0]].pos).collect();
        foe_hexes.sort_by_key(|a| (a.q, a.r));

        // ================= 1. 大本营守军（2 个叠在大本营格上） =================
        for id in self.garrison.clone() {
            let Some(&i) = own_idx.get(id.as_str()) else { continue };
            decided[i] = true;
            let u = &w.units[i];
            if u.pos == my_hq {
                hold(&mut orders, u);
                self.last_dest.remove(&u.id);
            } else if g.cell(my_hq).is_some_and(|c| foe_cnt[c] == 0) {
                self.go(w, &g, &foe_cnt, i, my_hq, None, &mut orders);
            } else if hex_distance(u.pos, my_hq) == 1 {
                if u.path.first() != Some(&my_hq) || u.path.len() != 1 {
                    orders.push(Order { unit: u.id.clone(), path: Some(vec![my_hq]), ..Default::default() });
                }
            } else {
                self.go(w, &g, &foe_cnt, i, my_hq, Some(1), &mut orders);
            }
        }

        // 最近是否看见敌军（接触计时）
        let foe_near_front = w.units.iter().any(|e| {
            e.faction != me && e.strength > 0.0 && {
                let (c, _) = axial_to_offset(e.pos);
                fwd * (c - self.line_col) >= -4 && hex_distance(e.pos, my_hq) > 16
            }
        });
        if foe_near_front {
            self.last_contact_tick = w.tick;
        }

        // ================= 2. 双翼偷袭 =================
        let hq_ours = g.cell(foe_hq).is_some_and(|c| {
            !foe_units.contains_key(&c) && w.units.iter().any(|u| u.faction == me && u.strength > 0.0 && u.pos == foe_hq)
        });
        let total_foe_inf = (w.per_side_count().max(0) - w.per_side_count().max(0) / 5) as usize;
        let unseen_inf = total_foe_inf.saturating_sub(self.ever_seen_inf.len());
        let known_near_foe_hq = self.intel.values().any(|r| hex_distance(r.pos, foe_hq) <= 6);
        let deduced_empty_hq = total_foe_inf >= 8 && unseen_inf <= 1 && !known_near_foe_hq;
        let hq_seen_empty = in_sight(foe_hq) && g.cell(foe_hq).is_some_and(|c| !foe_units.contains_key(&c));
        let hq_urgent = (hq_seen_empty || deduced_empty_hq) && !hq_ours;
        self.run_wings(w, me, &g, &own_cnt, &foe_cnt, &foe_units, &foe_hexes, &own_idx, &mut decided, &mut orders, hq_urgent, hq_ours);

        // ---- 终局：正面长期无敌军且我方兵力明显占优 → 抽一半哨位+预备队组成攻城队直扑敌方大本营
        {
            let front_foe = self.intel.values().any(|r| {
                let (c, _) = axial_to_offset(r.pos);
                let rel = fwd * (c - self.line_col);
                (-8..=16).contains(&rel) && w.tick - r.tick <= 20 && hex_distance(r.pos, my_hq) > 14
            });
            if front_foe || w.tick < 240 {
                self.quiet_ticks = 0;
            } else {
                self.quiet_ticks += 1;
            }
            let own_str: f64 = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).map(|u| u.strength).sum();
            let vis_foe_n = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0).count();
            let strike_alive = self.wings.iter().any(|wg| wg.wp.len() == 1 && wg.wp[0] == foe_hq && !wg.ids.is_empty());
            if !strike_alive
                && !hq_ours
                && own_str > 500.0
                && w.tick >= 600
                && ((w.tick >= 800
                    && vis_foe_n == 0
                    && w.tick - self.last_seen_tick >= 300
                    && self.quiet_ticks >= 150)
                    || (vis_foe_n >= 1
                        && vis_foe_n <= 14
                        && w.tick - self.last_far_seen >= 150
                        && self.quiet_from_far_ok(w, me)))
            {
                let mut strike: Vec<String> = Vec::new();
                // 先抽预备队，再从离敌军最远的哨位里抽（大本营+刺猬环+炮群+其余哨位继续守家）
                for id in self.reserve.drain(..) {
                    strike.push(id);
                }
                let mut slot_quiet: Vec<(usize, i32)> = Vec::new();
                for (si, sl) in self.slots.iter().enumerate() {
                    let Some(id) = &sl.owner else { continue };
                    let Some(&ui) = own_idx.get(id.as_str()) else { continue };
                    let danger = w
                        .units
                        .iter()
                        .filter(|e| e.faction != me && e.strength > 0.0 && hex_distance(e.pos, w.units[ui].pos) <= 10)
                        .count() as i32;
                    slot_quiet.push((si, danger));
                }
                slot_quiet.sort_by_key(|&(si, danger)| (danger, si));
                let take_n = if vis_foe_n == 0 { 30 } else { 12 };
                let mut taken = 0;
                for (si, _) in slot_quiet {
                    if taken >= take_n {
                        break;
                    }
                    if self.slots[si].owner.is_some() {
                        if let Some(id) = self.slots[si].owner.take() {
                            strike.push(id);
                            taken += 1;
                        }
                    }
                }
                if !strike.is_empty() {
                    self.wings.push(Wing {
                        ids: strike,
                        phase: Phase::Fight,
                        wp: vec![foe_hq],
                        wp_idx: 0,
                        wp_since: w.tick,
                        stage_tick: w.tick,
                    });
                }
            }
        }

        // ================= 3. 大本营外圈刺猬环 =================
        {
            // 允许从预备队补环
            // 环位被敌军占了：就把敌格当作目标交给预备队/守军处理；这里环上活着的单位按规则行动
            for k in 0..self.ring.len() {
                let (post, id) = self.ring[k].clone();
                let Some(&i) = own_idx.get(id.as_str()) else { continue };
                if decided[i] {
                    continue;
                }
                decided[i] = true;
                let u = &w.units[i];
                let foe_adj: Vec<Axial> = u
                    .pos
                    .neighbors()
                    .into_iter()
                    .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] > 0))
                    .collect();
                // 环位死守（展开+挖壕+炮火支援）；只打踩到大本营/炮兵/残血之敌
                let mut did = false;
                if own_cnt[g.cell(u.pos).unwrap()] <= 1 {
                    if let Some(&tgt) = foe_adj.iter().min_by_key(|&&t| {
                        let eu = &foe_units[&g.cell(t).unwrap()];
                        let lead = eu.iter().map(|&k| w.units[k].strength).fold(0.0f64, f64::max);
                        let art = eu.iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
                        let worthy = art || t == my_hq || lead < 22.0;
                        if !worthy { return 100000; }
                        (if art { 0 } else if t == my_hq { 10 } else { 20 }) + lead as i32
                    }) {
                        let cc = g.cell(tgt).unwrap();
                        let eu = &foe_units[&cc];
                        let lead = eu.iter().map(|&k| w.units[k].strength).fold(0.0f64, f64::max);
                        let art = eu.iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
                        if art || tgt == my_hq || lead < 22.0 {
                            if u.path.first() != Some(&tgt) || u.path.len() != 1 {
                                orders.push(Order { unit: u.id.clone(), path: Some(vec![tgt]), ..Default::default() });
                            }
                            self.last_dest.remove(&u.id);
                            did = true;
                        }
                    }
                }
                if did {
                    continue;
                }
                if u.pos == post {
                    hold(&mut orders, u);
                    self.last_dest.remove(&u.id);
                } else if g.cell(post).is_some_and(|c| foe_cnt[c] == 0) {
                    self.go(w, &g, &foe_cnt, i, post, None, &mut orders);
                } else {
                    hold(&mut orders, u);
                    self.last_dest.remove(&u.id);
                }
            }
        }

        // ================= 4. 后方威胁评估（记忆+可见） =================
        struct Threat {
            pos: Axial,
            d_hq: i32,
        }
        let mut rear: Vec<Threat> = Vec::new();
        for rec in self.intel.values() {
            let (ec, er) = axial_to_offset(rec.pos);
            let d_hq = hex_distance(rec.pos, my_hq);
            let behind = fwd * (self.line_col - ec) >= 1;
            let edge_corridor = (er <= 7 || er >= w.rows - 8) && fwd * (ec - hq_col) < ahead_edge(w);
            if d_hq <= HQ_ALERT || behind || edge_corridor {
                rear.push(Threat { pos: rec.pos, d_hq });
            }
        }
        rear.sort_by_key(|t| (t.d_hq, t.pos.q, t.pos.r));

        // ================= 5. 正面控制区哨位 =================
        // 补缺口：空哨位由最近的预备队补上（紧迫缺口或预备队有余力时才补）
        for k in 0..self.slots.len() {
            if self.slots[k].owner.is_some() {
                continue;
            }
            let cell = self.slots[k].pos;
            let urgent = w.units.iter().any(|e| e.faction != me && e.strength > 0.0 && hex_distance(e.pos, cell) <= 6);
            let spare = self.reserve.len() > if rear.is_empty() { 4 } else { 8 };
            if !(urgent || spare) {
                continue;
            }
            // 从预备队或者空闲的正面哨位（相邻行）抽
            if let Some(j) = (0..self.reserve.len()).filter(|&j| {
                own_idx.get(self.reserve[j].as_str()).is_some_and(|&i| !decided[i])
            }).min_by_key(|&j| {
                let ui = own_idx[self.reserve[j].as_str()];
                (hex_distance(w.units[ui].pos, cell), self.reserve[j].clone())
            }) {
                let id = self.reserve.remove(j);
                self.slots[k].owner = Some(id);
            }
        }
        // 哨位单位行动
        let foe_adj_slot: Vec<Axial> = {
            let mut v: Vec<Axial> = Vec::new();
            for s in &self.slots {
                if let Some(id) = &s.owner {
                    if let Some(&i) = own_idx.get(id.as_str()) {
                        for b in w.units[i].pos.neighbors() {
                            if g.cell(b).is_some_and(|c| foe_cnt[c] > 0) {
                                v.push(b);
                            }
                        }
                    }
                }
            }
            v.sort_by_key(|a| (a.q, a.r));
            v.dedup();
            v
        };
        for si in 0..self.slots.len() {
            let cell = self.slots[si].pos;
            let Some(id) = self.slots[si].owner.clone() else { continue };
            let Some(&i) = own_idx.get(id.as_str()) else { continue };
            if decided[i] {
                continue;
            }
            decided[i] = true;
            let u = &w.units[i];
            if u.pos == cell {
                // 贴着敌军：守在壕里（展开+挖壕吃满减伤，自动直射+减速敌军）；只打炮兵/残血/踩到大本营的
                let adj: Vec<Axial> = cell.neighbors().into_iter().filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] > 0)).collect();
                let mut did = false;
                if own_cnt[g.cell(cell).unwrap()] <= 1 {
                    let mut pick: Option<(f64, Axial)> = None;
                    for &t in &adj {
                        let cc = match g.cell(t) { Some(c) => c, None => continue };
                        let eu = match foe_units.get(&cc) { Some(v) => v, None => continue };
                        let lead = eu.iter().map(|&k| w.units[k].strength).fold(0.0f64, f64::max);
                        let art = eu.iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
                        let dirs = cell.neighbors().into_iter().filter(|&s| g.cell(s).is_some_and(|c| own_cnt[c] > 0) && s.neighbors().contains(&t)).count();
                        let worthy = art || t == my_hq || (lead < 22.0) || (lead < 40.0 && dirs >= 2);
                        if worthy {
                            let sc = if art { -1000.0 } else { -lead } + dirs as f64 * 5.0;
                            if pick.is_none_or(|b| sc > b.0) {
                                pick = Some((sc, t));
                            }
                        }
                    }
                    if let Some((_, tgt)) = pick {
                        if u.path.first() != Some(&tgt) || u.path.len() != 1 {
                            orders.push(Order { unit: u.id.clone(), path: Some(vec![tgt]), ..Default::default() });
                        }
                        self.last_dest.remove(&u.id);
                        did = true;
                    }
                }
                if !did {
                    hold(&mut orders, u);
                    self.last_dest.remove(&u.id);
                }
            } else if g.cell(cell).is_some_and(|c| foe_cnt[c] == 0) {
                self.go(w, &g, &foe_cnt, i, cell, None, &mut orders);
            } else if hex_distance(u.pos, cell) == 1 {
                if u.path.first() != Some(&cell) || u.path.len() != 1 {
                    orders.push(Order { unit: u.id.clone(), path: Some(vec![cell]), ..Default::default() });
                }
                self.last_dest.remove(&u.id);
            } else {
                self.go(w, &g, &foe_cnt, i, cell, Some(1), &mut orders);
            }
        }

        // ================= 6. 机动预备队 =================
        let mut free_res: Vec<usize> = self
            .reserve
            .iter()
            .filter_map(|id| own_idx.get(id.as_str()).copied())
            .filter(|&i| !decided[i])
            .collect();
        free_res.sort_by_key(|&i| (hex_distance(w.units[i].pos, my_hq), i));

        let res_col = (self.line_col - fwd * 5).clamp(2, w.cols - 3);
        let res_posts = [
            offset_to_axial((hq_col + fwd * 1).clamp(1, w.cols - 2), (hq_row - 3).clamp(1, w.rows - 2)),
            offset_to_axial((hq_col + fwd * 1).clamp(1, w.cols - 2), (hq_row + 3).clamp(1, w.rows - 2)),
            offset_to_axial((hq_col + fwd * 2).clamp(1, w.cols - 2), hq_row),
            offset_to_axial(res_col, (hq_row - 10).clamp(1, w.rows - 2)),
            offset_to_axial(res_col, (hq_row + 10).clamp(1, w.rows - 2)),
        ];
        let res_caps = [3usize, 3, 3, 2, 2];
        let mut res_left: Vec<usize> = Vec::new();
        if !free_res.is_empty() {
            let direct_threats: Vec<Axial> = rear.iter().filter(|t| t.d_hq <= 16 || fwd * (self.line_col - axial_to_offset(t.pos).0) >= 2).map(|t| t.pos).filter(|p| g.cell(*p).is_some_and(|c| foe_units.contains_key(&c))).collect();
            let front_attacks = foe_adj_slot.clone();
            if !rear.is_empty() {
                let targets: Vec<Axial> = direct_threats.iter().copied().take(4).collect();
                if !targets.is_empty() {
                    let mut dirs_on: HashMap<Axial, i32> = HashMap::new();
                    let mut slot_cnt: HashMap<Axial, i32> = HashMap::new();
                    for (_, id) in self.ring.iter() {
                        if let Some(&ui) = own_idx.get(id.as_str()) {
                            for b in w.units[ui].pos.neighbors() {
                                if targets.contains(&b) {
                                    *dirs_on.entry(b).or_default() += 1;
                                }
                            }
                        }
                    }
                    let mut rear_assigned = 0usize;
                    for &i in &free_res {
                        if rear_assigned >= 10 {
                            res_left.push(i);
                            continue;
                        }
                        decided[i] = true;
                        let u = &w.units[i];
                        let mut best: Option<(f64, Axial, Axial)> = None; // score, target, slot
                        for &t in &targets {
                            let tc = match g.cell(t) { Some(c) => c, None => continue };
                            let lead_str: f64 = w.units[foe_units[&tc][0]].strength;
                            let nd = *dirs_on.get(&t).unwrap_or(&0);
                            if nd >= 3 {
                                continue;
                            }
                            let tv = 60.0 - 6.0 * hex_distance(t, my_hq) as f64 - 0.15 * lead_str + nd as f64 * 16.0;
                            let uc = g.cell(u.pos).unwrap();
                            if u.pos.neighbors().contains(&t) && own_cnt[uc] == 0 {
                                let sc = tv + 15.0;
                                if best.is_none_or(|b| sc > b.0) {
                                    best = Some((sc, t, u.pos));
                                }
                            }
                            for s in t.neighbors() {
                                let Some(sc_cell) = g.cell(s) else { continue };
                                if foe_cnt[sc_cell] > 0 || s == my_hq {
                                    continue;
                                }
                                let crowd = *slot_cnt.get(&s).unwrap_or(&0);
                                let sc = tv - 7.0 * hex_distance(u.pos, s) as f64 - 30.0 * crowd as f64 - 20.0 * own_cnt[sc_cell] as f64;
                                if best.is_none_or(|b| sc > b.0) {
                                    best = Some((sc, t, s));
                                }
                            }
                        }
                        if let Some((_, t, s)) = best {
                            rear_assigned += 1;
                            *slot_cnt.entry(s).or_default() += 1;
                            if s == u.pos || u.pos.neighbors().contains(&t) {
                                if u.path.first() != Some(&t) || u.path.len() != 1 {
                                    orders.push(Order { unit: u.id.clone(), path: Some(vec![t]), ..Default::default() });
                                }
                                self.last_dest.remove(&u.id);
                                *dirs_on.entry(t).or_default() += 1;
                            } else {
                                *dirs_on.entry(t).or_default() += 1;
                                self.go(w, &g, &foe_cnt, i, s, None, &mut orders);
                            }
                        } else {
                            decided[i] = false;
                            res_left.push(i);
                        }
                    }
                } else {
                    // 守二环：大本营 1 环已经被环位占住，预备队站 2 环
                    let mut cand: Vec<Axial> = Vec::new();
                    for p in my_hq.neighbors() {
                        for b in p.neighbors() {
                            if b != my_hq
                                && hex_distance(b, my_hq) == 2
                                && g.inside(b)
                                && g.cell(b).is_some_and(|c| foe_cnt[c] == 0)
                                && !cand.contains(&b)
                            {
                                cand.push(b);
                            }
                        }
                    }
                    let anchor = direct_threats.first().copied().unwrap_or(my_hq);
                    cand.sort_by_key(|&b| (hex_distance(b, anchor), axial_to_offset(b).1, axial_to_offset(b).0));
                    for (k, &i) in free_res.iter().enumerate() {
                        decided[i] = true;
                        let u = &w.units[i];
                        if let Some(&p) = cand.get(k % cand.len().max(1)) {
                            if u.pos == p {
                                hold(&mut orders, u);
                            } else {
                                self.go(w, &g, &foe_cnt, i, p, None, &mut orders);
                            }
                        } else {
                            hold(&mut orders, u);
                        }
                    }
                }
            } else {
                // 正面被啃：预备队去夹击（一格一个连、一个敌格最多 2 路，最多 8 个连），其余回去待命
                if !front_attacks.is_empty() {
                    let mut claim: HashMap<Axial, i32> = HashMap::new();
                    let mut dirs: HashMap<Axial, i32> = HashMap::new();
                    for &t in &front_attacks {
                        let mut d = 0;
                        for s in t.neighbors() {
                            if g.cell(s).is_some_and(|c| own_cnt[c] > 0) {
                                d += 1;
                            }
                        }
                        dirs.insert(t, d);
                    }
                    let mut assigned = 0usize;
                    for &i in &free_res {
                        if assigned >= 8 {
                            res_left.push(i);
                            continue;
                        }
                        decided[i] = true;
                        assigned += 1;
                        let u = &w.units[i];
                        let uc = g.cell(u.pos).unwrap();
                        let mut best: Option<(f64, Axial, Axial)> = None;
                        for &t in &front_attacks {
                            let tc = match g.cell(t) { Some(c) => c, None => continue };
                            let eu = match foe_units.get(&tc) { Some(v) => v, None => continue };
                            let lead = eu.iter().map(|&k| w.units[k].strength).fold(0.0f64, f64::max);
                            let art = eu.iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
                            let nd = *dirs.get(&t).unwrap_or(&0);
                            if nd >= 3 {
                                continue;
                            }
                            let tv = 60.0 - 0.18 * lead + 12.0 * nd as f64 + if art { 40.0 } else { 0.0 };
                            if u.pos.neighbors().contains(&t) && own_cnt[uc] == 1 {
                                let sc = tv;
                                if best.is_none_or(|b| sc > b.0) {
                                    best = Some((sc, t, u.pos));
                                }
                            }
                            for s in t.neighbors() {
                                let Some(scell) = g.cell(s) else { continue };
                                if foe_cnt[scell] > 0 {
                                    continue;
                                }
                                let crowd = *claim.get(&s).unwrap_or(&0);
                                let sc = tv - 7.0 * hex_distance(u.pos, s) as f64 - 35.0 * crowd as f64 - 25.0 * own_cnt[scell] as f64;
                                if best.is_none_or(|b| sc > b.0) {
                                    best = Some((sc, t, s));
                                }
                            }
                        }
                        if let Some((_, t, s)) = best {
                            if s == u.pos || u.pos.neighbors().contains(&t) {
                                if u.path.first() != Some(&t) || u.path.len() != 1 {
                                    orders.push(Order { unit: u.id.clone(), path: Some(vec![t]), ..Default::default() });
                                }
                                self.last_dest.remove(&u.id);
                                *dirs.entry(t).or_default() += 1;
                            } else {
                                *claim.entry(s).or_default() += 1;
                                *dirs.entry(t).or_default() += 1;
                                self.go(w, &g, &foe_cnt, i, s, None, &mut orders);
                            }
                        } else {
                            res_left.push(i);
                            decided[i] = false;
                        }
                    }
                } else {
                    res_left = free_res.clone();
                }
            }
        }
        // 剩余预备队回待命点：靠近大本营的 3 个点（护家预备队）+ 战线后 2 个点
        {
            let mut used = [0usize; 5];
            let mut left = res_left.clone();
            left.sort_by_key(|&i| (hex_distance(w.units[i].pos, my_hq), w.units[i].id.clone()));
            for &i in &left {
                if decided[i] {
                    continue;
                }
                decided[i] = true;
                let u = &w.units[i];
                let pick = (0..res_posts.len())
                    .filter(|&k| used[k] < res_caps[k])
                    .min_by_key(|&k| {
                        (hex_distance(u.pos, res_posts[k]), k)
                    });
                let Some(k) = pick else { continue };
                used[k] += 1;
                let p = res_posts[k];
                if u.pos == p {
                    hold(&mut orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    self.go(w, &g, &foe_cnt, i, p, None, &mut orders);
                }
            }
        }

        // ================= 7. 炮兵 =================
        let mut remaining: HashMap<usize, f64> = HashMap::new();
        let mut bombarded: HashSet<Axial> = HashSet::new();
        let line_cells: Vec<Axial> = self.slots.iter().map(|s| s.pos).collect();
        let line_near = |a: Axial| -> i32 {
            let mut best = i32::MAX;
            for &p in &line_cells {
                let d = hex_distance(p, a);
                if d < best {
                    best = d;
                }
            }
            best
        };
        let mut gun_ids: Vec<String> = self.gun_posts.keys().cloned().collect();
        gun_ids.sort();
        // 炮兵机动：大本营告急 → 炮群覆盖大本营；否则移到战线最吃紧的地段后面
        let mut near_hq = false;
        let mut sum_r = 0.0;
        let mut sum_w = 0.0;
        for rec in self.intel.values() {
            if hex_distance(rec.pos, my_hq) <= 18 {
                near_hq = true;
            }
            let (c, r) = axial_to_offset(rec.pos);
            let rel = fwd * (c - self.line_col);
            if (-10..=14).contains(&rel) {
                let wgt = rec.strength.max(20.0);
                sum_r += r as f64 * wgt;
                sum_w += wgt;
            }
        }
        let focus_row = if near_hq {
            hq_row
        } else if sum_w > 0.0 {
            (sum_r / sum_w).round() as i32
        } else {
            hq_row
        };
        let gun_n = gun_ids.len() as i32;
        let art_c = (hq_col + fwd * (self.line_col_distance().max(6) - 8)).clamp(2, w.cols - 3);
        for (gk, id) in gun_ids.iter().enumerate() {
            let Some(&gi) = own_idx.get(id.as_str()) else { continue };
            decided[gi] = true;
            let u = &w.units[gi];
            let prow = (focus_row - gun_n / 2 + gk as i32).clamp(1, w.rows - 2);
            let pcol = if gk % 2 == 0 { art_c } else { (art_c + fwd).clamp(2, w.cols - 3) };
            let post = offset_to_axial(pcol, prow);

            // 敌步兵贴近：后撤一格远离敌人（优先向大本营方向）
            let inf_close = foe_hexes.iter().any(|&e| {
                hex_distance(e, u.pos) <= 2 && foe_units[&g.cell(e).unwrap()].iter().any(|&k| w.units[k].kind == UnitKind::Infantry)
            });
            if inf_close {
                if let Some(back) = neighbors_for(u.pos, me)
                    .into_iter()
                    .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                    .max_by_key(|&b| {
                        let min_e = foe_hexes.iter().map(|&e| hex_distance(e, b)).min().unwrap_or(10);
                        min_e * 12 - own_cnt[g.cell(b).unwrap()] * 8 - hex_distance(b, post)
                    })
                {
                    if u.path.first() != Some(&back) || u.path.len() != 1 {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![back]), ..Default::default() });
                    }
                    self.last_dest.remove(&u.id);
                    continue;
                }
            }

            let my_atk = tpl(u.kind).attack * ranged_ratio(u) * stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));
            let mut best: Option<(f64, Axial)> = None;
            for &e in &foe_hexes {
                let dd = hex_distance(u.pos, e);
                if dd < 2 || dd > ARTILLERY.range {
                    continue;
                }
                let ec = g.cell(e).unwrap();
                let units = &foe_units[&ec];
                let mut total = 0.0;
                let mut has_art = false;
                let mut kills = 0.0;
                for &k in units {
                    let t = &w.units[k];
                    let rem = remaining.get(&k).copied().unwrap_or(t.strength);
                    if rem <= 0.0 {
                        continue;
                    }
                    let mut shot = casualties(my_atk, tpl(t.kind).defense * ratio(t)) * entrench_factor_art(t.entrench);
                    if t.deployed() {
                        shot *= DEPLOYED_ART_FACTOR;
                    }
                    total += shot.min(rem);
                    if shot * 0.9 >= rem {
                        kills += 1.0;
                    }
                    if t.kind == UnitKind::Artillery {
                        has_art = true;
                    }
                }
                if total <= 0.0 {
                    continue;
                }
                let d_hq = hex_distance(e, my_hq);
                let d_line = line_near(e);
                let first = !bombarded.contains(&e);
                let mut sc = total * if has_art { 4.0 } else { 1.0 } + kills * if has_art { 15.0 } else { 8.0 };
                if d_hq <= GUN_HQ_R {
                    sc += (GUN_HQ_R + 1 - d_hq) as f64 * 8.0 + if first { 4.0 } else { 0.0 };
                }
                if d_line <= 1 {
                    sc += 18.0;
                } else if d_line <= 3 {
                    sc += (4 - d_line) as f64 * 3.0;
                }
                // 集火：已经有炮打这个格子的，后续炮继续压上去（集中毁伤、拆壕、压制）
                if !first {
                    sc *= 1.25;
                }
                if best.is_none_or(|b| sc > b.0) {
                    best = Some((sc, e));
                }
            }
            if let Some((_, target)) = best {
                bombarded.insert(target);
                for &k in &foe_units[&g.cell(target).unwrap()] {
                    let t = &w.units[k];
                    let mut shot = casualties(my_atk, tpl(t.kind).defense * ratio(t)) * entrench_factor_art(t.entrench);
                    if t.deployed() {
                        shot *= DEPLOYED_ART_FACTOR;
                    }
                    *remaining.entry(k).or_insert(t.strength) -= shot;
                }
                if u.bombard_target != Some(target) {
                    orders.push(Order { unit: u.id.clone(), bombard: Some(target), ..Default::default() });
                }
                self.last_dest.remove(&u.id);
            } else if u.pos == post {
                hold(&mut orders, u);
                self.last_dest.remove(&u.id);
            } else {
                self.go(w, &g, &foe_cnt, gi, post, None, &mut orders);
            }
        }

        orders
    }

    #[allow(clippy::too_many_arguments)]
    fn run_wings(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        foe_hexes: &[Axial],
        own_idx: &HashMap<&str, usize>,
        decided: &mut [bool],
        orders: &mut Vec<Order>,
        hq_urgent: bool,
        hq_ours: bool,
    ) {
        if self.wings.is_empty() {
            return;
        }
        let foe_hq = self.foe_hq;
        let fwd = self.fwd;
        let hq_cell = g.cell(foe_hq).unwrap();
        let hq_enemies: Vec<usize> = foe_units.get(&hq_cell).cloned().unwrap_or_default();

        let mut alive_members: Vec<Vec<usize>> = Vec::new();
        for wg in &self.wings {
            let v: Vec<usize> = wg.ids.iter().filter_map(|id| own_idx.get(id.as_str()).copied()).collect();
            for &i in &v {
                decided[i] = true;
            }
            alive_members.push(v);
        }

        // 两翼阶段推进（March → Stage → Fight）
        let wing_count = self.wings.len();
        let mut all_staged_or_fighting = true;
        for k in 0..self.wings.len() {
            if alive_members[k].is_empty() {
                continue;
            }
            let wg = &self.wings[k];
            match wg.phase {
                Phase::March => {
                    let wp = wg.wp[wg.wp_idx];
                    let members = &alive_members[k];
                    let near = members.iter().filter(|&&i| hex_distance(w.units[i].pos, wp) <= 3).count();
                    let last = wg.wp_idx + 1 == wg.wp.len();
                    if (near as f64) >= WP_NEAR * members.len() as f64 || w.tick - wg.wp_since >= 34 {
                        if last {
                            self.wings[k].phase = Phase::Stage;
                            self.wings[k].stage_tick = w.tick;
                        } else {
                            self.wings[k].wp_idx += 1;
                            self.wings[k].wp_since = w.tick;
                        }
                    }
                    if self.wings[k].phase == Phase::March {
                        all_staged_or_fighting = false;
                    }
                }
                Phase::Stage => {}
                Phase::Fight => {}
            }
        }
        // Stage → Fight
        let min_staged = self
            .wings
            .iter()
            .enumerate()
            .filter(|(k, wg)| !alive_members[*k].is_empty() && wg.phase == Phase::Stage)
            .count();
        for (k, wg) in self.wings.iter_mut().enumerate() {
            if wg.phase != Phase::Stage {
                continue;
            }
            let members = &alive_members[k];
            if members.is_empty() {
                continue;
            }
            let stage = *wg.wp.last().unwrap();
            let near = members.iter().filter(|&&i| hex_distance(w.units[i].pos, stage) <= 4).count();
            let waited = w.tick - wg.stage_tick;
            let ready = (near as f64) >= 0.6 * members.len() as f64
                || waited >= STAGE_WAIT
                || members.len() <= 4
                || hq_urgent
                || (all_staged_or_fighting && min_staged == 0);
            if ready {
                wg.phase = Phase::Fight;
            }
        }
        // 全员 Fight 时：如果两翼都已就位或等待超时，也允许另一翼开打（上面条件已包含）

        // ---- 执行
        for k in 0..wing_count {
            let members = alive_members[k].clone();
            if members.is_empty() {
                continue;
            }
            let phase = self.wings[k].phase;
            match phase {
                Phase::March | Phase::Stage => {
                    let wg = &self.wings[k];
                    let goal = if phase == Phase::March { wg.wp[wg.wp_idx] } else { *wg.wp.last().unwrap() };
                    // 走廊遭遇：紧贴的薄敌就打掉，否则赶路
                    let mut attacking: Vec<usize> = Vec::new();
                    if phase == Phase::March {
                        let mut foe_cells: Vec<Axial> = Vec::new();
                        for &i in &members {
                            for b in w.units[i].pos.neighbors() {
                                if g.cell(b).is_some_and(|c| foe_cnt[c] > 0) && !foe_cells.contains(&b) {
                                    foe_cells.push(b);
                                }
                            }
                        }
                        for e in foe_cells {
                            let ec = g.cell(e).unwrap();
                            let eu = &foe_units[&ec];
                            let k_adj = members.iter().filter(|&&i| w.units[i].pos.neighbors().contains(&e)).count();
                            let has_art = eu.iter().any(|&j| w.units[j].kind == UnitKind::Artillery);
                            let min_str = eu.iter().map(|&j| w.units[j].strength).fold(f64::MAX, f64::min);
                            let (ecol, erow) = axial_to_offset(e);
                            let in_lane = erow <= 4 || erow >= w.rows - 5;
                            let blocking = in_lane && fwd * (ecol - axial_to_offset(w.units[members[0]].pos).0) > 0;
                            let fight = (eu.len() <= 1 && (min_str < 62.0 || has_art) && k_adj >= 2)
                                || (blocking && eu.len() <= 1 && k_adj >= 2)
                                || (blocking && eu.len() <= 2 && k_adj >= 4);
                            if fight {
                                for &i in &members {
                                    if w.units[i].pos.neighbors().contains(&e) {
                                        if w.units[i].path.first() != Some(&e) || w.units[i].path.len() != 1 {
                                            orders.push(Order { unit: w.units[i].id.clone(), path: Some(vec![e]), ..Default::default() });
                                        }
                                        self.last_dest.remove(&w.units[i].id);
                                        attacking.push(i);
                                    }
                                }
                            }
                        }
                    }
                    for &i in &members {
                        if attacking.contains(&i) {
                            continue;
                        }
                        let u = &w.units[i];
                        if u.pos == goal {
                            hold(orders, u);
                            self.last_dest.remove(&u.id);
                        } else {
                            self.go(w, &g, foe_cnt, i, goal, None, orders);
                        }
                    }
                }
                Phase::Fight => {
                    // 敌格目标：大本营周围 8 格内的可见敌军；只有已经到大本营跟前（10 格内）才理会贴身的挡路敌军，
                    // 否则只赶路（A* 会绕开敌格），免得在敌战线后跟挖壕的守军纠缠
                    let mut targets: Vec<Axial> = foe_hexes
                        .iter()
                        .copied()
                        .filter(|&e| {
                            let ec = g.cell(e).unwrap();
                            let art = foe_units[&ec].iter().any(|&j| w.units[j].kind == UnitKind::Artillery);
                            hex_distance(e, foe_hq) <= 8
                                || (art && (hex_distance(e, foe_hq) <= 12 || members.iter().any(|&m| hex_distance(w.units[m].pos, e) <= 10)))
                                || members.iter().any(|&m| w.units[m].pos.neighbors().contains(&e))
                        })
                        .collect();
                    targets.sort_by_key(|a| (hex_distance(*a, foe_hq), a.q, a.r));
                    if targets.is_empty() {
                        // 敌大本营周边无敌人：夺城/守城
                        self.hold_hq(w, me, g, own_cnt, foe_cnt, &members, orders);
                    } else {
                        self.assault_hq(w, me, g, own_cnt, foe_cnt, foe_units, &members, &targets, &hq_enemies, hq_ours, orders);
                    }
                }
            }
        }
    }

    /// 敌方大本营周围没有敌人：留 2 个在大本营上，其余占住大本营 6 个邻格当盾牌。
    #[allow(clippy::too_many_arguments)]
    fn hold_hq(
        &mut self,
        w: &World,
        _me: Faction,
        g: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        members: &[usize],
        orders: &mut Vec<Order>,
    ) {
        let foe_hq = self.foe_hq;
        // 已在大本营上的
        let mut on_hq: Vec<usize> = members.iter().copied().filter(|&i| w.units[i].pos == foe_hq).collect();
        on_hq.sort_by_key(|&i| w.units[i].id.clone());
        let mut keep: Vec<usize> = on_hq.iter().take(2).copied().collect();
        let mut rest: Vec<usize> = members.iter().copied().filter(|&i| !keep.contains(&i)).collect();
        // 需要让第 2 个上大本营
        if keep.len() < 2 {
            if let Some(pos) = rest.iter().position(|&i| w.units[i].pos.neighbors().contains(&foe_hq)) {
                let i = rest.remove(pos);
                keep.push(i);
            } else if let Some(&i) = rest.iter().min_by_key(|&&i| (hex_distance(w.units[i].pos, foe_hq), i)) {
                keep.push(i);
                rest.retain(|&x| x != i);
            }
        }
        // 大本营邻格盾牌（每格至多 2）
        let mut posts: Vec<Axial> = foe_hq.neighbors().into_iter().filter(|&b| g.inside(b) && g.cell(b).is_some_and(|c| foe_cnt[c] == 0)).collect();
        posts.sort_by_key(|&p| (axial_to_offset(p).1, axial_to_offset(p).0));
        let mut claim: HashMap<Axial, i32> = HashMap::new();
        // 先保持已在盾位上的单位
        for &i in &rest {
            if posts.contains(&w.units[i].pos) {
                *claim.entry(w.units[i].pos).or_default() += 1;
            }
        }
        rest.sort_by_key(|&i| (hex_distance(w.units[i].pos, foe_hq), i));
        for &i in &rest {
            let u = &w.units[i];
            if posts.contains(&u.pos) && claim[&u.pos] <= 2 {
                hold(orders, u);
                self.last_dest.remove(&u.id);
                continue;
            }
            // 选一个未满 2 的邻格
            let pick = posts.iter().copied().filter(|&p| g.cell(p).is_some_and(|c| foe_cnt[c] == 0)).map(|p| {
                let cnt = *claim.get(&p).unwrap_or(&0);
                (cnt as i64 * 100 + hex_distance(u.pos, p) as i64, p)
            }).min_by_key(|x| x.0).map(|x| x.1);
            if let Some(p) = pick {
                *claim.entry(p).or_default() += 1;
                if u.pos == p {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    let idx = (0..w.units.len()).find(|&j| w.units[j].id == u.id).unwrap();
                    self.go(w, g, foe_cnt, idx, p, None, orders);
                }
            } else {
                hold(orders, u);
                self.last_dest.remove(&u.id);
            }
        }
        for &i in &keep {
            let u = &w.units[i];
            if u.pos == foe_hq {
                hold(orders, u);
                self.last_dest.remove(&u.id);
            } else if w.units[i].pos.neighbors().contains(&foe_hq) {
                let idx = (0..w.units.len()).find(|&j| w.units[j].id == u.id).unwrap();
                if g.cell(foe_hq).is_some_and(|c| foe_cnt[c] == 0) {
                    self.go(w, g, foe_cnt, idx, foe_hq, None, orders);
                } else {
                    let e = w.units[i].pos;
                    if w.units[i].path.first() != Some(&foe_hq) {
                        orders.push(Order { unit: w.units[i].id.clone(), path: Some(vec![foe_hq]), ..Default::default() });
                    }
                    let _ = e;
                }
            } else {
                let idx = (0..w.units.len()).find(|&j| w.units[j].id == u.id).unwrap();
                self.go(w, g, foe_cnt, idx, foe_hq, Some(1), orders);
            }
        }
        let _ = own_cnt;
    }

    #[allow(clippy::too_many_arguments)]
    fn assault_hq(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        members: &[usize],
        targets: &[Axial],
        hq_enemies: &[usize],
        hq_ours: bool,
        orders: &mut Vec<Order>,
    ) {
        let foe_hq = self.foe_hq;
        let hq_free_of_foe = hq_enemies.is_empty();
        // 大本营已是我方的：留 2 个钉在大本营格上（无敌时），其余打周围敌
        let mut pinned: Vec<usize> = Vec::new();
        if hq_free_of_foe {
            let mut on_hq: Vec<usize> = members.iter().copied().filter(|&i| w.units[i].pos == foe_hq).collect();
            on_hq.sort_by_key(|&i| w.units[i].id.clone());
            pinned = on_hq.iter().take(2).copied().collect();
        }
        let mut dirs_on: HashMap<Axial, i32> = HashMap::new();
        let mut slot_cnt: HashMap<Axial, i32> = HashMap::new();
        // 已在场上的己方单位（非偷袭队）算一个方向
        for &t in targets {
            let mut d = 0;
            for a in t.neighbors() {
                if let Some(c) = g.cell(a) {
                    if own_cnt[c] > 0 && !w.units.iter().enumerate().any(|(k, u)| u.pos == a && members.contains(&k)) {
                        d += 1;
                    }
                }
            }
            dirs_on.insert(t, d);
        }
        let mut free: Vec<usize> = members.iter().copied().filter(|&i| !pinned.contains(&i)).collect();
        free.sort_by_key(|&i| (hex_distance(w.units[i].pos, foe_hq), i));
        // 若大本营无敌但没人在上面：派最近的 1~2 个直接上大本营
        if hq_free_of_foe && pinned.len() < 2 {
            let mut extra: Vec<usize> = Vec::new();
            for _ in 0..(2 - pinned.len()) {
                if let Some(pos) = free.iter().position(|&i| w.units[i].pos.neighbors().contains(&foe_hq)) {
                    extra.push(free.remove(pos));
                } else if let Some(&i) = free.iter().min_by_key(|&&i| (hex_distance(w.units[i].pos, foe_hq), i)) {
                    free.retain(|&x| x != i);
                    extra.push(i);
                } else {
                    break;
                }
            }
            for &i in &extra {
                let u = &w.units[i];
                if u.pos == foe_hq {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else if u.pos.neighbors().contains(&foe_hq) && g.cell(foe_hq).is_some_and(|c| foe_cnt[c] == 0) {
                    let idx = (0..w.units.len()).find(|&j| w.units[j].id == u.id).unwrap();
                    self.go(w, g, foe_cnt, idx, foe_hq, None, orders);
                } else {
                    let idx = (0..w.units.len()).find(|&j| w.units[j].id == u.id).unwrap();
                    self.go(w, g, foe_cnt, idx, foe_hq, Some(1), orders);
                }
            }
            for &i in &extra {
                pinned.push(i);
            }
        }

        for &i in &pinned {
            let u = &w.units[i];
            hold(orders, u);
            self.last_dest.remove(&u.id);
        }
        // 其余分配攻击目标：一格一个连，一个敌格最多 4 路；炮优先（先拔炮再拔城）
        for &i in &free {
            let u = &w.units[i];
            let uc = g.cell(u.pos).unwrap();
            let own_here = own_cnt[uc];
            let mut best: Option<(f64, Axial, Axial)> = None; // score, target, slot
            for &t in targets {
                let tc = match g.cell(t) {
                    Some(c) => c,
                    None => continue,
                };
                let eu = match foe_units.get(&tc) {
                    Some(v) => v,
                    None => continue,
                };
                let lead = *eu.iter().max_by(|&&a, &&b| w.units[a].strength.total_cmp(&w.units[b].strength)).unwrap();
                let has_art = eu.iter().any(|&j| w.units[j].kind == UnitKind::Artillery);
                let nd = *dirs_on.get(&t).unwrap_or(&0);
                if nd >= 6 {
                    continue;
                }
                let tv = 60.0 - 5.0 * hex_distance(t, foe_hq) as f64
                    + if t == foe_hq { 70.0 } else { 0.0 }
                    - 0.12 * w.units[lead].strength
                    + if has_art { 95.0 } else { 0.0 }
                    + 14.0 * nd as f64;
                if u.pos.neighbors().contains(&t) {
                    // 从当前格直接打：同格多于 1 个连就吃亏（炮击覆盖整格、堆叠降攻）
                    let sc = tv + 12.0 - 14.0 * (own_here - 1) as f64;
                    if best.is_none_or(|b| sc > b.0) {
                        best = Some((sc, t, u.pos));
                    }
                }
                for s2 in t.neighbors() {
                    let Some(scell) = g.cell(s2) else { continue };
                    if foe_cnt[scell] > 0 || s2 == foe_hq {
                        continue;
                    }
                    let crowd = *slot_cnt.get(&s2).unwrap_or(&0);
                    let sc = tv - 6.5 * hex_distance(u.pos, s2) as f64 - 30.0 * crowd as f64 - 16.0 * own_cnt[scell] as f64;
                    if best.is_none_or(|b| sc > b.0) {
                        best = Some((sc, t, s2));
                    }
                }
            }
            if let Some((_, t, s)) = best {
                if s == u.pos || u.pos.neighbors().contains(&t) {
                    if u.path.first() != Some(&t) || u.path.len() != 1 {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![t]), ..Default::default() });
                    }
                    self.last_dest.remove(&u.id);
                    *dirs_on.entry(t).or_default() += 1;
                } else {
                    *slot_cnt.entry(s).or_default() += 1;
                    *dirs_on.entry(t).or_default() += 1;
                    let idx = (0..w.units.len()).find(|&j| w.units[j].id == u.id).unwrap();
                    self.go(w, g, foe_cnt, idx, s, None, orders);
                }
            } else {
                // 没位子：围着大本营站（避开同格扎堆）
                let idx = (0..w.units.len()).find(|&j| w.units[j].id == u.id).unwrap();
                self.go(w, g, foe_cnt, idx, foe_hq, Some(2), orders);
            }
            let _ = (me, own_cnt, hq_ours);
        }
    }

    fn go(&mut self, w: &World, g: &Grid, foe_cnt: &[i32], i: usize, goal: Axial, stop_at: Option<i32>, orders: &mut Vec<Order>) {
        let u = &w.units[i];
        if u.pos == goal {
            hold(orders, u);
            return;
        }
        if let Some(&(d, t)) = self.last_dest.get(&u.id) {
            let blocked = u.path.iter().take(2).any(|&a| g.cell(a).is_some_and(|c| foe_cnt[c] > 0));
            if d == goal && !u.path.is_empty() && !blocked && w.tick - t < 4 {
                return;
            }
        }
        let (mut path, reached_goal) = self.astar.find(g, foe_cnt, u.pos, goal);
        if let Some(k) = stop_at {
            if reached_goal {
                path.truncate(path.len().saturating_sub(k as usize));
            } else if let Some(p) = path.iter().position(|&a| hex_distance(a, goal) <= k) {
                path.truncate(p + 1);
            }
        }
        if let Some(p) = path.iter().position(|&a| g.cell(a).is_some_and(|c| foe_cnt[c] > 0)) {
            path.truncate(p);
        }
        self.last_dest.insert(u.id.clone(), (goal, w.tick));
        if path.is_empty() {
            hold(orders, u);
        } else if u.path != path {
            orders.push(Order { unit: u.id.clone(), path: Some(path), ..Default::default() });
        }
    }
}

fn ahead_edge(w: &World) -> i32 {
    if w.cols >= 40 { 24 } else { w.cols / 4 }
}

fn hold(orders: &mut Vec<Order>, u: &Unit) {
    if !u.path.is_empty() || u.bombard_target.is_some() {
        orders.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
    }
}

#[derive(Default)]
struct AStar {
    cols: i32,
    positions: Vec<Axial>,
    neighbors: Vec<[Option<usize>; 6]>,
    step_cost: Vec<i32>,
    expansion_limit: usize,
    g: Vec<i32>,
    from: Vec<i32>,
    stamp: Vec<u32>,
    epoch: u32,
}

impl AStar {
    fn begin_turn(&mut self, grid: &Grid, own_cnt: &[i32], foe_cnt: &[i32], expansion_limit: usize) {
        self.expansion_limit = expansion_limit;
        let n = own_cnt.len();
        if self.positions.len() != n || self.cols != grid.cols {
            self.cols = grid.cols;
            self.positions = (0..n as i32).map(|c| offset_to_axial(c % grid.cols, c / grid.cols)).collect();
            self.neighbors = self.positions.iter().map(|a| a.neighbors().map(|b| grid.cell(b))).collect();
            self.step_cost.resize(n, 0);
            self.g.resize(n, 0);
            self.from.resize(n, -1);
            self.stamp.resize(n, 0);
        }
        for (cost, &count) in self.step_cost.iter_mut().zip(own_cnt) {
            *cost = 10 + count * 2;
        }
        for (c, _) in foe_cnt.iter().enumerate().filter(|&(_, &count)| count > 0) {
            for &b in self.neighbors[c].iter().flatten() {
                self.step_cost[b] += 4;
            }
        }
    }

    fn find(&mut self, grid: &Grid, foe_cnt: &[i32], start: Axial, goal: Axial) -> (Vec<Axial>, bool) {
        self.epoch += 1;
        let (Some(sc), Some(gc)) = (grid.cell(start), grid.cell(goal)) else { return (Vec::new(), false) };
        let mut open = BinaryHeap::new();
        self.stamp[sc] = self.epoch;
        self.g[sc] = 0;
        self.from[sc] = -1;
        let start_dist = hex_distance(start, goal);
        open.push(Reverse((start_dist * 10, 0i32, sc)));
        let mut expanded = 0;
        let mut frontier = (start_dist, 0, sc);
        let mut end = None;
        while let Some(Reverse((estimate, gcost, c))) = open.pop() {
            if c == gc {
                end = Some(gc);
                break;
            }
            if gcost > self.g[c] {
                continue;
            }
            expanded += 1;
            frontier = frontier.min(((estimate - gcost) / 10, gcost, c));
            if expanded > self.expansion_limit {
                if self.expansion_limit < MAX_PATH_EXPANSIONS {
                    end = Some(frontier.2);
                }
                break;
            }
            for &bc in self.neighbors[c].iter().flatten() {
                if foe_cnt[bc] > 0 && bc != gc {
                    continue;
                }
                let ng = gcost + self.step_cost[bc];
                if self.stamp[bc] != self.epoch || ng < self.g[bc] {
                    self.stamp[bc] = self.epoch;
                    self.g[bc] = ng;
                    self.from[bc] = c as i32;
                    open.push(Reverse((ng + hex_distance(self.positions[bc], goal) * 10, ng, bc)));
                }
            }
        }
        let Some(end) = end else { return (Vec::new(), false) };
        let mut path = Vec::new();
        let mut c = end as i32;
        while c >= 0 && c as usize != sc {
            path.push(self.positions[c as usize]);
            c = self.from[c as usize];
        }
        path.reverse();
        (path, end == gc)
    }
}
