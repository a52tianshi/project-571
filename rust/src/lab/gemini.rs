//! AI 擂台选手「Gemini」（id: `lab-gemini`）。只改这个文件。
//!
//! 核心战略：「神盾双覆盖战线 + 零停顿极边双钳合围 + 走廊遭遇围歼 + 二阶段斜行重锤破城」
//! 1. 神盾黄金几何布防：
//!    - 战线设于 `hq_col + 14`（100 档第 20/71 列），两端微向后折形成防迂回护翼，一格一兵满 100% 攻效挖深壕锁死正面。
//!    - 中央主力炮群错列排在 `hq_col + 8..9`（第 14~15 / 76~77 列），一格一炮防敌溅射；利用 10 格射程几何黄金点，**原地同时覆盖正面战线前 5 列与己方大本营周边的偷家敌军**。
//! 2. 刺猬护家圈与智能静默回援：
//!    - 2 个核心驻军死守大本营；机动预备队在后方 6 列待命（战线未覆盖极边视野时自动前出兼任南北雷达哨）。
//!    - 敌绕后军团越线或逼近大本营时，预备队与**正面 16 格内确无敌情的静默战线步兵**按威胁比例内线回援（正面接战时绝不抽空防线！），构筑大本营 1~2 环反夹击刺猬阵，配合中央炮群与侧翼回撤火炮全歼偷袭者。
//! 3. 第 1 回合零停顿双翼极边钳击 + 走廊遭遇围歼 + 自适应同步攻城：
//!    - 第 1 回合双翼沿南北极边（0..2 与 rows-3..rows-1）高速滑行推进（中途航点提前切换不顿步，提速 40+ 回合）。
//!    - 走廊遭遇战微操：若途中与敌方无炮掩护、未挖深壕的绕后小队迎头相遇，立即就地分格包抄集火点杀敌尖兵，打穿走廊后继续推进；若遇敌有炮掩护的主阵地拐角则贴极边高速绕过绝不恋战。
//!    - 自适应同步攻城：敌大本营空虚或守军单薄（<=3 连）时先到一翼立即突击夺城；敌大本营驻有重兵预备队（如 recon）时双翼在敌后死角同步会师，24 连以 6 路反堆叠阵型（优先背面 0 工事盲区，每格上限 2 连吃满 2.0x 夹击加成，外层阻援破障）强行拔城。
//! 4. 零平局二阶段步炮重锤破城（Breaker Mode）：
//!    - 若侦知敌方全军龟缩大本营铁桶阵，或双翼拼尽后战局僵持，正面全军与 20 门火炮立即解锁转入斜行重锤卷击，集中全军火炮在敌阵一端翼尖形成 5:1 局部火炮优势逐格拆壕歼敌，彻底杜绝平局。
//! 5. 引擎级两阶段火炮分配：先为每个近战交战格指派 1 门压制拆壕炮（触发整格反击减半、减速及 -12 拆壕），再以 0.90 抗随机下限逐门核算集火点杀敌炮兵与高密堆叠格。

use crate::arena::vision_mask;
use crate::engine::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};

pub const ID: &str = "lab-gemini";
pub const NAME: &str = "Gemini";

const FLANK_SHARE: f64 = 0.30;
const RESERVE_SHARE: f64 = 0.10;
const LANE_WIDTH: i32 = 3;
const WAYPOINT_STEP: i32 = 10;

const HQ_ALERT_DIST: i32 = 18;
const INTEL_TTL_REAR: i32 = 75;
const INTEL_TTL_TAC: i32 = 50;

const STAGE_DIST: i32 = 4;
const SLOT_RADIUS: i32 = 16;
const ART_STANDOFF: i32 = 8;
const ART_RETREAT: i32 = 3;
const ART_LEASH: i32 = 9;
const INF_LEASH: i32 = 4;
const GUARD_RADIUS: i32 = 5;

const LARGE_BATTLE_PATH_BUDGET: usize = 160_000;
const MAX_PATH_EXPANSIONS: usize = 16_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WingPhase {
    March,
    Stage,
    Strike,
    Clamp,
}

struct Wing {
    members: Vec<String>,
    base_row: i32,
    inward: i32,
    phase: WingPhase,
    route: Vec<(Axial, bool)>,
    step: usize,
    step_since: i32,
    staged_tick: Option<i32>,
}

#[derive(Clone, Copy)]
struct EnemyRecord {
    pos: Axial,
    kind: UnitKind,
    strength: f64,
    tick: i32,
}

#[derive(Default)]
pub struct Ai {
    formed: bool,
    line_col: i32,
    art_base_col: i32,

    slots: Vec<(Axial, Option<String>)>,
    garrison: Vec<String>,
    reserve: Vec<String>,
    guns: HashMap<String, Axial>,
    wings: Vec<Wing>,

    breaker_mode: bool,
    breaker_start_tick: Option<i32>,
    breaker_assault: bool,
    focus_anchor: Option<(Axial, i32)>,
    last_front_contact_tick: i32,

    known_dug: Vec<[i32; 6]>,
    known_cols: i32,
    known_rows: i32,
    intel: HashMap<String, EnemyRecord>,
    ever_seen_inf: HashSet<String>,

    last_dest: HashMap<String, (Axial, i32)>,
    astar: AStar,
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

#[inline]
fn casualties(atk: f64, def: f64) -> f64 {
    if atk <= 0.0 {
        return 0.0;
    }
    let raw = if atk <= def {
        f64::max(1.5, atk * 0.14)
    } else {
        f64::max(1.5, def * 0.14 + (atk - def) * 0.38)
    };
    raw * LETHALITY_FACTOR
}

#[inline]
fn melee_ratio(u: &Unit) -> f64 {
    f64::max(0.25, u.strength / tpl(u.kind).max_strength)
}

#[inline]
fn ranged_ratio(u: &Unit) -> f64 {
    f64::max(0.30, u.strength / tpl(u.kind).max_strength)
}

impl Ai {
    pub fn new() -> Ai {
        Ai::default()
    }

    fn build_wing_route(&self, w: &World, me: Faction, base_row: i32, inward: i32) -> Vec<(Axial, bool)> {
        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let edge = if fwd == 1 { w.cols - 1 } else { 0 };
        let (_, foe_row) = axial_to_offset(headquarters(w.cols, w.rows, me.enemy()));
        let mut route = Vec::new();

        let mut col = self.line_col + fwd * 6;
        while fwd * (edge - col) > 0 {
            route.push((offset_to_axial(col.clamp(0, w.cols - 1), base_row), false));
            col += fwd * WAYPOINT_STEP;
        }
        route.push((offset_to_axial(edge, base_row), false));

        // 40 档及以上均采用 11 行迷雾外隐身集结（全员距离 >= 11 完全在敌 10 格视野外同步会师）；极小图（<40）4 行快扑！
        let stage_rows = if w.per_side_count() < 40 { 4 } else { 11 };
        let stage_row = (foe_row - inward * stage_rows).clamp(2, w.rows - 3);
        let mut row = base_row;
        while inward * (stage_row - row) > 0 {
            row += inward * (WAYPOINT_STEP - 2);
            if inward * (row - stage_row) >= 0 {
                break;
            }
            route.push((offset_to_axial(edge, row.clamp(0, w.rows - 1)), true));
        }
        route.push((offset_to_axial(edge, stage_row), true));
        route
    }

    fn form(&mut self, w: &World, me: Faction) {
        self.formed = true;
        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let my_hq = headquarters(w.cols, w.rows, me);
        let (hq_col, hq_row) = axial_to_offset(my_hq);

        let mine: Vec<&Unit> = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).collect();
        let front_proj = mine.iter().map(|u| fwd * axial_to_offset(u.pos).0).max().unwrap_or(0);
        let spawn_front = front_proj * fwd;

        // 中大规模战线距大本营 15 列留足反突破纵深，中央炮群在 hq_col + 9（距 my_hq 恰好 9 <= 10 格射程内！）仍兼顾正面与大本营；小规模距大本营 12 列！
        let ahead_hq = if w.per_side_count() < 40 { 12 } else { 15 };
        let ahead_spawn = if w.per_side_count() < 40 { 2 } else { 3 };
        self.line_col = if fwd == 1 {
            (hq_col + ahead_hq).max(spawn_front + ahead_spawn)
        } else {
            (hq_col - ahead_hq).min(spawn_front - ahead_spawn)
        }
        .clamp(3, w.cols - 4);
        let art_off = if w.per_side_count() < 40 { 8 } else { 9 };
        self.art_base_col = (hq_col + fwd * art_off).clamp(2, w.cols - 3);
        if fwd * (self.line_col - self.art_base_col) > 6 {
            self.art_base_col = self.line_col - fwd * 5;
        }

        let max_line = (w.rows - 2 * (LANE_WIDTH + 1)).max(4) as usize;
        let mut inf: Vec<&Unit> = mine.iter().copied().filter(|u| u.kind == UnitKind::Infantry).collect();
        let n = inf.len();

        let (flank_n, reserve_n, line_n) = if n >= 16 {
            let f = (((n as f64 * FLANK_SHARE).round() as usize) / 2) * 2;
            let r = ((n as f64 * RESERVE_SHARE).round() as usize).max(3);
            let l = n.saturating_sub(f + r).min(max_line);
            let extra_r = n.saturating_sub(f + l);
            (f, extra_r, l)
        } else {
            let r = (n / 4).max(1);
            (0, r, n - r)
        };

        // 1. 预备队与核心大本营驻军
        inf.sort_by_key(|u| (hex_distance(u.pos, my_hq), u.id.clone()));
        let res_units: Vec<String> = inf.drain(..reserve_n.min(inf.len())).map(|u| u.id.clone()).collect();
        let gar_n = if n >= 12 { (n / 50).clamp(2, 5) } else { 1 }.min(res_units.len());
        self.garrison = res_units[..gar_n].to_vec();
        self.reserve = res_units[gar_n..].to_vec();

        // 2. 双翼极边钳击团
        inf.sort_by_key(|u| (axial_to_offset(u.pos).1, -fwd * axial_to_offset(u.pos).0, u.id.clone()));
        let half = flank_n / 2;
        let north_ids: Vec<String> = inf.drain(..half.min(inf.len())).map(|u| u.id.clone()).collect();
        let south_ids: Vec<String> = inf
            .drain(inf.len().saturating_sub(flank_n - half)..)
            .map(|u| u.id.clone())
            .collect();

        if !north_ids.is_empty() {
            let r_north = self.build_wing_route(w, me, 0, 1);
            self.wings.push(Wing {
                members: north_ids,
                base_row: 0,
                inward: 1,
                phase: WingPhase::March,
                route: r_north,
                step: 0,
                step_since: w.tick,
                staged_tick: None,
            });
        }
        if !south_ids.is_empty() {
            let b_row = (w.rows - 1).max(0);
            let r_south = self.build_wing_route(w, me, b_row, -1);
            self.wings.push(Wing {
                members: south_ids,
                base_row: b_row,
                inward: -1,
                phase: WingPhase::March,
                route: r_south,
                step: 0,
                step_since: w.tick,
                staged_tick: None,
            });
        }
        if self.wings.is_empty() {
            self.breaker_mode = true;
            self.breaker_start_tick = Some(w.tick);
        }

        // 3. 正面连续神盾战线（两端各 2 格微向后折形成防包抄拒绝护翼，且仍与主线严格相邻不断链！）
        let top = (hq_row - line_n as i32 / 2)
            .clamp(LANE_WIDTH, (w.rows - LANE_WIDTH - line_n as i32).max(LANE_WIDTH));
        let bottom = top + line_n as i32 - 1;

        // 构建从 top 到 bottom 的连续钩形战线：主段在 line_col，最北/最南端各缩回 1 列护翼
        let mut slot_coords: Vec<Axial> = Vec::with_capacity(line_n);
        for k in 0..line_n as i32 {
            let r = (top + k).clamp(0, w.rows - 1);
            let mut c = self.line_col;
            if line_n >= 16 && (k == 0 || k + 1 == line_n as i32) {
                let candidate = offset_to_axial((self.line_col - fwd).clamp(1, w.cols - 2), r);
                let adj_row = if k == 0 { top + 1 } else { bottom - 1 };
                let main_neighbor = offset_to_axial(self.line_col, adj_row.clamp(0, w.rows - 1));
                if hex_distance(candidate, main_neighbor) == 1 {
                    c = (self.line_col - fwd).clamp(1, w.cols - 2);
                }
            }
            slot_coords.push(offset_to_axial(c, r));
        }
        self.slots = slot_coords.into_iter().map(|p| (p, None)).collect();

        inf.sort_by_key(|u| (axial_to_offset(u.pos).1, u.id.clone()));
        for (k, u) in inf.into_iter().enumerate() {
            if k < self.slots.len() {
                self.slots[k].1 = Some(u.id.clone());
            } else {
                self.reserve.push(u.id.clone());
            }
        }

        // 4. 火炮群布防：一格一炮绝不堆叠
        let mut guns: Vec<&Unit> = mine.iter().copied().filter(|u| u.kind == UnitKind::Artillery).collect();
        guns.sort_by_key(|u| (axial_to_offset(u.pos).1, u.id.clone()));
        let gn = guns.len();
        if gn > 0 {
            let wing_each = if gn >= 10 { gn / 5 } else { 0 };
            let center_n = gn - 2 * wing_each;
            let mut gun_posts: Vec<Axial> = Vec::with_capacity(gn);
            let wing_col = (self.line_col - fwd * 3).clamp(1, w.cols - 2);

            let n_mid = top + (bottom - top).max(4) / 5;
            for k in 0..wing_each as i32 {
                let r = (n_mid - wing_each as i32 + 1 + 2 * k).clamp(2, w.rows - 3);
                let c = (wing_col - fwd * (k % 2)).clamp(1, w.cols - 2);
                gun_posts.push(offset_to_axial(c, r));
            }
            let c_start = hq_row - (center_n as i32) / 2;
            for k in 0..center_n as i32 {
                let r = (c_start + k).clamp(2, w.rows - 3);
                let c = (self.art_base_col + fwd * (k % 2)).clamp(1, w.cols - 2);
                gun_posts.push(offset_to_axial(c, r));
            }
            let s_mid = bottom - (bottom - top).max(4) / 5;
            for k in 0..wing_each as i32 {
                let r = (s_mid - wing_each as i32 + 1 + 2 * k).clamp(2, w.rows - 3);
                let c = (wing_col - fwd * (k % 2)).clamp(1, w.cols - 2);
                gun_posts.push(offset_to_axial(c, r));
            }

            gun_posts.sort_by_key(|&p| axial_to_offset(p).1);
            let mut used_cells: HashSet<Axial> = HashSet::new();
            for (u, mut p) in guns.into_iter().zip(gun_posts) {
                if used_cells.contains(&p) {
                    if let Some(nb) = p.neighbors().into_iter().find(|nb| {
                        let (nc, nr) = axial_to_offset(*nb);
                        nc >= 1 && nr >= 1 && nc < w.cols - 1 && nr < w.rows - 1 && !used_cells.contains(nb)
                    }) {
                        p = nb;
                    }
                }
                used_cells.insert(p);
                self.guns.insert(u.id.clone(), p);
            }
        }
    }

    #[inline]
    fn enemy_trench_vs(&self, w: &World, g: &Grid, foe_idx: usize, from: Axial) -> i32 {
        let e = &w.units[foe_idx];
        if e.entrench <= 0 {
            return 0;
        }
        match (g.cell(e.pos), hex_dir_toward(e.pos, from)) {
            (Some(ti), Some(d)) if ti < self.known_dug.len() => trench_from(&self.known_dug[ti], d),
            _ => e.entrench,
        }
    }

    pub fn plan(&mut self, w: &World, me: Faction) -> Vec<Order> {
        let g = Grid { cols: w.cols, rows: w.rows };
        let n = (w.cols * w.rows) as usize;
        if self.known_dug.len() != n || self.known_cols != w.cols || self.known_rows != w.rows {
            self.known_dug = vec![[0; 6]; n];
            self.known_cols = w.cols;
            self.known_rows = w.rows;
        }
        if !self.formed {
            self.form(w, me);
        }

        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let my_hq = headquarters(w.cols, w.rows, me);
        let (hq_col, hq_row) = axial_to_offset(my_hq);

        // ---- 1. 战场态势、视野与 6 向工事记忆更新
        let mut own_cnt = vec![0i32; n];
        let mut foe_cnt = vec![0i32; n];
        let mut foe_units: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut own_id_to_idx: HashMap<&str, usize> = HashMap::new();

        for (i, u) in w.units.iter().enumerate() {
            if u.strength <= 0.0 {
                continue;
            }
            let Some(c) = g.cell(u.pos) else { continue };
            if u.faction == me {
                own_cnt[c] += 1;
                own_id_to_idx.insert(u.id.as_str(), i);
            } else {
                foe_cnt[c] += 1;
                foe_units.entry(c).or_default().push(i);
            }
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

        self.garrison.retain(|id| own_id_to_idx.contains_key(id.as_str()));
        self.reserve.retain(|id| own_id_to_idx.contains_key(id.as_str()));
        self.guns.retain(|id, _| own_id_to_idx.contains_key(id.as_str()));
        for wing in self.wings.iter_mut() {
            wing.members.retain(|id| own_id_to_idx.contains_key(id.as_str()));
        }
        for s in self.slots.iter_mut() {
            if s.1.as_ref().is_some_and(|id| !own_id_to_idx.contains_key(id.as_str())) {
                s.1 = None;
            }
        }

        // 确保核心大本营驻军始终满编（2 连）
        {
            let all_inf_cnt = w
                .units
                .iter()
                .filter(|u| u.faction == me && u.strength > 0.0 && u.kind == UnitKind::Infantry)
                .count();
            let want_gar = if all_inf_cnt >= 12 { (all_inf_cnt / 50).clamp(2, 5) } else { 1 }.min(all_inf_cnt);
            while self.garrison.len() < want_gar {
                if !self.reserve.is_empty() {
                    let best_k = (0..self.reserve.len())
                        .min_by_key(|&k| hex_distance(w.units[own_id_to_idx[self.reserve[k].as_str()]].pos, my_hq))
                        .unwrap();
                    self.garrison.push(self.reserve.remove(best_k));
                } else if let Some(slot_k) = (0..self.slots.len())
                    .filter(|&k| self.slots[k].1.is_some())
                    .min_by_key(|&k| {
                        let id = self.slots[k].1.as_ref().unwrap();
                        hex_distance(w.units[own_id_to_idx[id.as_str()]].pos, my_hq)
                    })
                {
                    self.garrison.push(self.slots[slot_k].1.take().unwrap());
                } else {
                    break;
                }
            }
        }

        // 更新敌情记忆（含兵种记忆与全局累计已现身敌方步兵番号统计）
        let mut visible_foe_ids: HashSet<&str> = HashSet::new();
        for u in w.units.iter().filter(|u| u.faction != me && u.strength > 0.0) {
            visible_foe_ids.insert(u.id.as_str());
            if u.kind == UnitKind::Infantry {
                self.ever_seen_inf.insert(u.id.clone());
            }
            self.intel.insert(
                u.id.clone(),
                EnemyRecord { pos: u.pos, kind: u.kind, strength: u.strength, tick: w.tick },
            );
        }
        self.intel.retain(|id, rec| {
            visible_foe_ids.contains(id.as_str()) || (!in_sight(rec.pos) && w.tick - rec.tick <= INTEL_TTL_REAR)
        });

        let known_foe_guns: Vec<Axial> = self
            .intel
            .values()
            .filter(|r| r.kind == UnitKind::Artillery && w.tick - r.tick <= INTEL_TTL_TAC)
            .map(|r| r.pos)
            .collect();

        let own_total = own_id_to_idx.len();
        let path_limit = if w.per_side_count() > 250 {
            (LARGE_BATTLE_PATH_BUDGET / own_total.max(1)).min(MAX_PATH_EXPANSIONS)
        } else {
            MAX_PATH_EXPANSIONS
        };
        self.astar.begin_turn(&g, &own_cnt, &foe_cnt, path_limit);

        let mut orders: Vec<Order> = Vec::new();
        let mut decided = vec![false; w.units.len()];

        // ---- 2. 核心大本营驻军（死守 my_hq 挖壕）
        for id in self.garrison.clone() {
            let Some(&i) = own_id_to_idx.get(id.as_str()) else { continue };
            decided[i] = true;
            let u = &w.units[i];
            if u.pos == my_hq {
                hold(&mut orders, u);
                self.last_dest.remove(&u.id);
            } else if g.cell(my_hq).is_some_and(|c| foe_cnt[c] == 0) {
                self.go(w, &g, &foe_cnt, i, my_hq, None, &mut orders);
            } else {
                orders.push(Order { unit: u.id.clone(), move_to: Some(my_hq), ..Default::default() });
            }
        }

        // ---- 3. 双翼极边钳击团推进、走廊围歼与自适应同步攻城
        let wing_clamper = self.run_wings(
            w,
            me,
            &g,
            &own_cnt,
            &foe_cnt,
            &foe_units,
            &own_id_to_idx,
            &known_foe_guns,
            in_sight,
            &mut decided,
            &mut orders,
        );

        // ---- 4. 后方威胁检测（敌绕后偷袭 / 突破战线）
        let mut rear_threats: Vec<(Axial, f64)> = Vec::new();
        for rec in self.intel.values() {
            let (ec, er) = axial_to_offset(rec.pos);
            let d_hq = hex_distance(rec.pos, my_hq);
            let behind_line = fwd * (self.line_col - ec) >= 2;
            let flank_bypass = fwd * (ec - hq_col) <= 22 && (er <= 7 || er >= w.rows - 8);
            if d_hq <= HQ_ALERT_DIST || behind_line || flank_bypass {
                rear_threats.push((rec.pos, rec.strength));
            }
        }

        let front_has_contact = w.units.iter().any(|e| {
            e.faction != me
                && e.strength > 0.0
                && fwd * (axial_to_offset(e.pos).0 - self.line_col) >= -1
                && fwd * (axial_to_offset(e.pos).0 - self.line_col) <= 10
        });
        if front_has_contact {
            self.last_front_contact_tick = w.tick;
        }

        // 二阶段破城切换条件：
        // 重要纪律：正面有敌军大军压境（!quiet_front）且敌兵力不少于我方正面时，绝不轻易走出 240 满值深壕去野外送死！
        // 仅在正面长期无敌军（对手龟缩/挂机/cqline 绕后已被我全歼）或我方总兵力已形成压倒性优势（>= 敌可见与记忆兵力 1.45 倍）时全军重锤出击破局！
        let total_wing_units: usize = self.wings.iter().map(|wg| wg.members.len()).sum();
        if !self.breaker_mode && rear_threats.is_empty() {
            let quiet_front = w.tick - self.last_front_contact_tick >= 60;
            let own_str: f64 = w.units.iter().filter(|u| u.faction == me && u.strength > 0.0).map(|u| u.strength).sum();
            let known_foe_str: f64 = self.intel.values().map(|r| r.strength).sum();
            let overwhelming = total_wing_units <= 2 && w.tick >= 300 && known_foe_str > 0.0 && own_str > known_foe_str * 1.45;
            if (wing_clamper && w.tick >= 200 && quiet_front)
                || (total_wing_units <= 3 && w.tick >= 240 && quiet_front)
                || (w.tick >= 420 && quiet_front)
                || overwhelming
            {
                self.breaker_mode = true;
                self.breaker_start_tick = Some(w.tick);
            }
        }

        // ---- 5. 后方刺猬防御圈 & 严格静默战线回援
        let mut borrowed_guns: HashSet<String> = HashSet::new();
        if !rear_threats.is_empty() {
            let threat_equiv: f64 = rear_threats.iter().map(|(_, s)| (*s / 85.0).max(0.75)).sum();
            let extra_want = ((threat_equiv * 0.95).ceil() as usize + 2).saturating_sub(self.garrison.len());

            let mut defenders: Vec<usize> = self
                .reserve
                .iter()
                .filter_map(|id| own_id_to_idx.get(id.as_str()).copied())
                .filter(|&i| !decided[i])
                .collect();

            // 若敌军已逼近大本营 11 格内且我方后方守军人数不足：允许从当前 4 格内无敌军交火的战线格隔格紧急抽调回援，绝不让大本营失守！
            let urgent_hq_foes = w
                .units
                .iter()
                .filter(|e| e.faction != me && e.strength > 0.0 && hex_distance(e.pos, my_hq) <= 11)
                .count();
            if defenders.len() < extra_want {
                let need_more = extra_want - defenders.len();
                let emergency = urgent_hq_foes + 1 > defenders.len() + self.garrison.len();
                let safe_radius = if emergency { 4 } else { 16 };
                let stride = if emergency { 3 } else { 2 };
                let mut quiet_line_units: Vec<(i32, usize)> = Vec::new();
                for (si, (slot_pos, opt_id)) in self.slots.iter().enumerate() {
                    let Some(id) = opt_id else { continue };
                    let Some(&ui) = own_id_to_idx.get(id.as_str()) else { continue };
                    if decided[ui] {
                        continue;
                    }
                    let foe_approaching_slot = w.units.iter().any(|e| {
                        e.faction != me
                            && e.strength > 0.0
                            && fwd * (axial_to_offset(e.pos).0 - self.line_col) >= -1
                            && hex_distance(e.pos, *slot_pos) <= safe_radius
                    });
                    if !foe_approaching_slot {
                        let prio = hex_distance(w.units[ui].pos, my_hq) + if si % stride != 1 { 12 } else { 0 };
                        quiet_line_units.push((prio, ui));
                    }
                }
                quiet_line_units.sort_by_key(|&(p, ui)| (p, ui));
                for (_, ui) in quiet_line_units.into_iter().take(need_more) {
                    defenders.push(ui);
                }
            }

            let threat_anchor = *rear_threats
                .iter()
                .min_by_key(|(p, _)| (hex_distance(*p, my_hq), p.q, p.r))
                .map(|(p, _)| p)
                .unwrap();

            let mut ring_posts: Vec<Axial> = Vec::new();
            let mut ring1: Vec<Axial> = my_hq
                .neighbors()
                .into_iter()
                .filter(|&b| g.inside(b) && g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                .collect();
            ring1.sort_by_key(|&b| (hex_distance(b, threat_anchor), b.q, b.r));
            ring_posts.extend(ring1.iter().copied());

            let mut ring2: Vec<Axial> = Vec::new();
            for &r1 in &ring1 {
                for b in r1.neighbors() {
                    if b != my_hq
                        && hex_distance(b, my_hq) == 2
                        && g.inside(b)
                        && g.cell(b).is_some_and(|c| foe_cnt[c] == 0)
                        && !ring2.contains(&b)
                    {
                        ring2.push(b);
                    }
                }
            }
            ring2.sort_by_key(|&b| (hex_distance(b, threat_anchor), b.q, b.r));
            ring_posts.extend(ring2);

            let close_vis_foes: Vec<Axial> = w
                .units
                .iter()
                .filter(|u| {
                    u.faction != me
                        && u.strength > 0.0
                        && (hex_distance(u.pos, my_hq) <= 12 || fwd * (self.line_col - axial_to_offset(u.pos).0) >= 2)
                })
                .map(|u| u.pos)
                .collect();
            let near_def_cnt = defenders.iter().filter(|&&i| hex_distance(w.units[i].pos, my_hq) <= 10).count()
                + self.garrison.len();
            // 核心纪律：在场守军少于来犯敌军时，绝不离开大本营 1 环刺猬壕沟去野外追击（占住 1 环邻格即可物理阻隔敌军碰触 my_hq 并吃满深壕与中央火炮支援）！
            // 仅当我方在场守军人数已明显占优时，才主动合围清剿残敌！
            let active_clear = !close_vis_foes.is_empty() && near_def_cnt >= close_vis_foes.len() + 2;

            let mut used_post = vec![false; ring_posts.len()];
            let mut claim_clear: HashMap<Axial, i32> = HashMap::new();
            for &i in &defenders {
                decided[i] = true;
                let u = &w.units[i];
                if active_clear {
                    let tgt = *close_vis_foes
                        .iter()
                        .min_by_key(|&&p| (hex_distance(p, my_hq) * 2 + hex_distance(p, u.pos), p.q, p.r))
                        .unwrap();
                    if hex_distance(u.pos, tgt) == 1 {
                        let uc = g.cell(u.pos).unwrap();
                        if own_cnt[uc] >= 2 {
                            if let Some(alt) = neighbors_for(u.pos, me).into_iter().find(|&nb| {
                                hex_distance(nb, tgt) == 1
                                    && g.cell(nb).is_some_and(|nc| foe_cnt[nc] == 0 && own_cnt[nc] == 0)
                                    && !claim_clear.contains_key(&nb)
                            }) {
                                claim_clear.insert(alt, 1);
                                if u.path.first() != Some(&alt) || u.path.len() != 1 {
                                    orders.push(Order { unit: u.id.clone(), path: Some(vec![alt]), ..Default::default() });
                                }
                                self.last_dest.remove(&u.id);
                                continue;
                            }
                        }
                        if u.path.first() != Some(&tgt) || u.path.len() != 1 {
                            orders.push(Order { unit: u.id.clone(), path: Some(vec![tgt]), ..Default::default() });
                        }
                        self.last_dest.remove(&u.id);
                    } else {
                        let slot = neighbors_for(tgt, me)
                            .into_iter()
                            .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                            .min_by_key(|&b| {
                                hex_distance(u.pos, b) * 6
                                    + (own_cnt[g.cell(b).unwrap()] + claim_clear.get(&b).copied().unwrap_or(0)) * 28
                            });
                        if let Some(s) = slot {
                            *claim_clear.entry(s).or_insert(0) += 1;
                            self.go(w, &g, &foe_cnt, i, s, None, &mut orders);
                        } else {
                            self.go(w, &g, &foe_cnt, i, tgt, Some(1), &mut orders);
                        }
                    }
                    continue;
                }

                let pick = (0..ring_posts.len())
                    .filter(|&k| !used_post[k])
                    .min_by_key(|&k| ((k / 6) as i32) * 18 + hex_distance(u.pos, ring_posts[k]) * 4 + (k as i32));
                if let Some(k) = pick {
                    used_post[k] = true;
                    let post = ring_posts[k];
                    if u.pos == post {
                        hold(&mut orders, u);
                        self.last_dest.remove(&u.id);
                    } else {
                        self.go(w, &g, &foe_cnt, i, post, None, &mut orders);
                    }
                } else {
                    self.go(w, &g, &foe_cnt, i, my_hq, Some(2), &mut orders);
                }
            }

            if threat_equiv >= 5.0 {
                for id in self.guns.keys() {
                    let Some(&gi) = own_id_to_idx.get(id.as_str()) else { continue };
                    let gu = &w.units[gi];
                    if hex_distance(gu.pos, my_hq) <= ARTILLERY.range - 1 {
                        continue;
                    }
                    let has_front_target = foe_units.values().any(|v| {
                        let ep = w.units[v[0]].pos;
                        let dd = hex_distance(gu.pos, ep);
                        (2..=ARTILLERY.range).contains(&dd)
                    });
                    if !has_front_target {
                        borrowed_guns.insert(id.clone());
                    }
                }
            }
        }

        // ---- 6. 二阶段破城模式 vs 一阶段神盾固守模式
        if self.breaker_mode {
            // 破城出击时仍留至多 3 个机动预备队在家里护住 my_hq 1 环防敌残部偷家
            if rear_threats.is_empty() {
                let keep_guard = 3.min(self.reserve.len() / 2);
                let res_col = (hq_col + fwd * 3).clamp(2, w.cols - 3);
                for k in 0..keep_guard {
                    let Some(&ui) = own_id_to_idx.get(self.reserve[k].as_str()) else { continue };
                    if decided[ui] {
                        continue;
                    }
                    decided[ui] = true;
                    let post = offset_to_axial(res_col, (hq_row + (k as i32) * 2 - 2).clamp(1, w.rows - 2));
                    if w.units[ui].pos == post {
                        hold(&mut orders, &w.units[ui]);
                    } else {
                        self.go(w, &g, &foe_cnt, ui, post, None, &mut orders);
                    }
                }
            }
            self.run_breaker(w, me, &g, &own_cnt, &foe_cnt, &foe_units, &known_foe_guns, in_sight, &mut decided, &mut orders);
            return orders;
        }

        // 预备队补缺口：正面 5 格内有敌军紧逼的缺口立即填补（防止 balanced / spearhead 从中路缺口直插大本营！）；无紧迫缺口时保留机动预备队护家！
        for k in 0..self.slots.len() {
            if self.slots[k].1.is_some() {
                continue;
            }
            let cell = self.slots[k].0;
            let urgent = w.units.iter().any(|e| e.faction != me && e.strength > 0.0 && hex_distance(e.pos, cell) <= 5);
            if !rear_threats.is_empty() && (!urgent || self.reserve.len() <= 3) {
                continue;
            }
            if self.reserve.len() <= 2 && !urgent {
                continue;
            }
            let best_j = (0..self.reserve.len())
                .filter(|&j| !decided[own_id_to_idx[self.reserve[j].as_str()]])
                .min_by_key(|&j| {
                    let ui = own_id_to_idx[self.reserve[j].as_str()];
                    (hex_distance(w.units[ui].pos, cell), j)
                });
            if let Some(j) = best_j {
                let id = self.reserve.remove(j);
                self.slots[k].1 = Some(id);
            }
        }

        for si in 0..self.slots.len() {
            let cell = self.slots[si].0;
            let Some(&i) = self.slots[si].1.as_ref().and_then(|id| own_id_to_idx.get(id.as_str())) else {
                continue;
            };
            if decided[i] {
                continue;
            }
            decided[i] = true;
            let u = &w.units[i];
            if u.pos == cell {
                hold(&mut orders, u);
                self.last_dest.remove(&u.id);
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

        // 空闲预备队：优先补齐南北侧翼视野哨位，其余驻守大本营前方 6 列内线枢纽
        let top_slot_row = self.slots.first().map(|s| axial_to_offset(s.0).1).unwrap_or(hq_row);
        let bot_slot_row = self.slots.last().map(|s| axial_to_offset(s.0).1).unwrap_or(hq_row);
        let res_col = (hq_col + fwd * 6).clamp(2, w.cols - 3);
        let mut sentry_posts: Vec<Axial> = Vec::new();
        if top_slot_row > 10 {
            sentry_posts.push(offset_to_axial((self.line_col - fwd * 2).clamp(2, w.cols - 3), 9.min(w.rows / 2)));
        }
        if bot_slot_row < w.rows - 11 {
            sentry_posts.push(offset_to_axial(
                (self.line_col - fwd * 2).clamp(2, w.cols - 3),
                (w.rows - 10).max(w.rows / 2),
            ));
        }

        let mut free_res: Vec<usize> = self
            .reserve
            .iter()
            .filter_map(|id| own_id_to_idx.get(id.as_str()).copied())
            .filter(|&i| !decided[i])
            .collect();
        for sp in sentry_posts {
            if let Some(pos_k) = (0..free_res.len()).min_by_key(|&k| hex_distance(w.units[free_res[k]].pos, sp)) {
                let ui = free_res.remove(pos_k);
                decided[ui] = true;
                let u = &w.units[ui];
                if u.pos == sp {
                    hold(&mut orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    self.go(w, &g, &foe_cnt, ui, sp, None, &mut orders);
                }
            }
        }
        for (k, ui) in free_res.into_iter().enumerate() {
            decided[ui] = true;
            let u = &w.units[ui];
            let col_layer = (k / 10) as i32;
            let in_layer = (k % 10) as i32;
            let off = if in_layer % 2 == 0 { in_layer } else { -in_layer - 1 };
            let c = (res_col - fwd * col_layer).clamp(2, w.cols - 3);
            let post = offset_to_axial(c, (hq_row + off * 2).clamp(2, w.rows - 3));
            if u.pos == post {
                hold(&mut orders, u);
                self.last_dest.remove(&u.id);
            } else {
                self.go(w, &g, &foe_cnt, ui, post, None, &mut orders);
            }
        }

        // ---- 7. 一阶段神盾火炮分配
        let mut foe_hexes: Vec<Axial> = foe_units.values().map(|v| w.units[v[0]].pos).collect();
        foe_hexes.sort_by_key(|a| (a.q, a.r));
        let line_cells: Vec<Axial> = self.slots.iter().map(|s| s.0).collect();
        let line_dist = bfs(&g, line_cells.iter().copied());

        let mut remaining_hp: HashMap<usize, f64> = HashMap::new();
        let mut hex_bombarded: HashSet<Axial> = HashSet::new();

        let mut gun_ids: Vec<String> = self.guns.keys().cloned().collect();
        gun_ids.sort();
        for id in &gun_ids {
            let Some(&gi) = own_id_to_idx.get(id.as_str()) else { continue };
            decided[gi] = true;
            let u = &w.units[gi];
            let post = if borrowed_guns.contains(id) {
                let row_off = (axial_to_offset(u.pos).1 - hq_row).clamp(-4, 4);
                offset_to_axial((hq_col + fwd * 7).clamp(1, w.cols - 2), (hq_row + row_off).clamp(1, w.rows - 2))
            } else {
                self.guns[id]
            };

            let inf_close = foe_hexes.iter().any(|&e| {
                hex_distance(e, u.pos) <= 2
                    && foe_units[&g.cell(e).unwrap()].iter().any(|&k| w.units[k].kind == UnitKind::Infantry)
            });
            if inf_close {
                if let Some(back) = neighbors_for(u.pos, me)
                    .into_iter()
                    .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                    .max_by_key(|&b| {
                        let min_e = foe_hexes.iter().map(|&e| hex_distance(e, b)).min().unwrap_or(10);
                        min_e * 12 - own_cnt[g.cell(b).unwrap()] * 8
                    })
                {
                    if u.path.first() != Some(&back) || u.path.len() != 1 {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![back]), ..Default::default() });
                    }
                    self.last_dest.remove(&u.id);
                    continue;
                }
            }

            let my_atk = tpl(u.kind).attack
                * ranged_ratio(u)
                * stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));

            let mut best_target: Option<(f64, Axial)> = None;
            if u.pos == post || hex_distance(u.pos, post) <= 2 {
                for &e in &foe_hexes {
                    let dd = hex_distance(u.pos, e);
                    if dd < 2 || dd > ARTILLERY.range {
                        continue;
                    }
                    let ec = g.cell(e).unwrap();
                    let units = &foe_units[&ec];
                    let mut total_dmg = 0.0;
                    let mut has_art = false;
                    let mut wounded_art_b = 0.0;
                    let mut kills = 0;
                    for &k in units {
                        let t = &w.units[k];
                        let rem = remaining_hp.get(&k).copied().unwrap_or(t.strength);
                        if rem <= 0.0 {
                            continue;
                        }
                        let shot = casualties(my_atk, tpl(t.kind).defense * melee_ratio(t)) * entrench_factor_art(t.entrench);
                        total_dmg += shot.min(rem / 0.90);
                        if shot * 0.90 >= rem {
                            kills += 1;
                        }
                        if t.kind == UnitKind::Artillery {
                            has_art = true;
                            wounded_art_b = f64::max(wounded_art_b, (1.0 - rem / ARTILLERY.max_strength).clamp(0.0, 1.0) * 14.0);
                        }
                    }
                    if total_dmg <= 0.0 {
                        continue;
                    }

                    let d_hq = hex_distance(e, my_hq);
                    let d_line = line_dist[ec];
                    let first_hit = !hex_bombarded.contains(&e);

                    let mut sc = total_dmg * if has_art { 3.5 } else { 1.0 }
                        + wounded_art_b
                        + (kills as f64) * if has_art { 20.0 } else { 7.0 };

                    if d_hq <= 13 {
                        sc += (15 - d_hq) as f64 * 8.5 + if first_hit { 18.0 } else { 0.0 };
                    }
                    if d_line <= 1 {
                        sc += if first_hit { 16.0 } else { 3.0 };
                    } else if d_line <= 3 {
                        sc += (4 - d_line) as f64 * 2.0 + if first_hit { 4.0 } else { 0.0 };
                    }

                    if best_target.is_none_or(|b| sc > b.0) {
                        best_target = Some((sc, e));
                    }
                }
            }

            if let Some((_, target)) = best_target {
                hex_bombarded.insert(target);
                for &k in &foe_units[&g.cell(target).unwrap()] {
                    let t = &w.units[k];
                    let shot = casualties(my_atk, tpl(t.kind).defense * melee_ratio(t)) * entrench_factor_art(t.entrench);
                    *remaining_hp.entry(k).or_insert(t.strength) -= shot * 0.90;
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

    /// 双翼极边钳击：紧凑高速推进 + 迷雾外 11 格隐身双翼同步会师 + 6 路包围与阻援盾墙
    #[allow(clippy::too_many_arguments)]
    fn run_wings(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        own_id_to_idx: &HashMap<&str, usize>,
        known_foe_guns: &[Axial],
        in_sight: impl Fn(Axial) -> bool,
        decided: &mut [bool],
        orders: &mut Vec<Order>,
    ) -> bool {
        if self.wings.is_empty() {
            return false;
        }
        let fwd = if me == Faction::Blue { 1 } else { -1 };
        let edge = if fwd == 1 { w.cols - 1 } else { 0 };
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let (foe_hq_col, foe_hq_row) = axial_to_offset(foe_hq);

        for wg in &self.wings {
            for id in &wg.members {
                if let Some(&i) = own_id_to_idx.get(id.as_str()) {
                    decided[i] = true;
                }
            }
        }

        let hq_empty = in_sight(foe_hq) && g.cell(foe_hq).is_some_and(|c| foe_cnt[c] == 0);

        // 1. 航点推进：保持 65% 紧凑队形，最终迷雾外集结位收拢至 82% 确保出迷雾瞬间重拳齐发！
        for fi in 0..self.wings.len() {
            if self.wings[fi].members.is_empty() {
                continue;
            }
            if self.wings[fi].phase == WingPhase::March {
                let is_last = self.wings[fi].step + 1 == self.wings[fi].route.len();
                let (wp, vertical) = self.wings[fi].route[self.wings[fi].step];
                let base_row = self.wings[fi].base_row;
                let inward = self.wings[fi].inward;
                let slot_of = |k: usize| -> Axial {
                    let (lat, depth) = ((k as i32) % LANE_WIDTH, (k as i32) / LANE_WIDTH);
                    let (wc, wr) = axial_to_offset(wp);
                    let (c, r) = if vertical {
                        (edge - fwd * lat, wr - inward * depth)
                    } else {
                        (wc - fwd * depth, base_row + inward * lat)
                    };
                    offset_to_axial(c.clamp(0, w.cols - 1), r.clamp(0, w.rows - 1))
                };

                let tol = if is_last { 2 } else { 3 };
                let near = self.wings[fi]
                    .members
                    .iter()
                    .enumerate()
                    .filter(|(k, id)| {
                        let ui = own_id_to_idx[id.as_str()];
                        hex_distance(w.units[ui].pos, slot_of(*k)) <= tol
                    })
                    .count();
                let need_ratio = if is_last { 0.82 } else { 0.65 };
                let max_wait = if is_last { 36 } else { 26 };
                if (near as f64) >= need_ratio * (self.wings[fi].members.len() as f64)
                    || w.tick - self.wings[fi].step_since >= max_wait
                {
                    if is_last {
                        self.wings[fi].phase = WingPhase::Stage;
                        self.wings[fi].staged_tick = Some(w.tick);
                    } else {
                        self.wings[fi].step += 1;
                        self.wings[fi].step_since = w.tick;
                    }
                }
            }
        }

        // 2. 敌后态势与迷雾外隐身同步会师策略
        let mut on_hq_cnt = 0usize;
        let mut near_hq_units = 0usize;
        let mut outer_hq_str = 0.0f64;
        let mut hq_guns = 0usize;
        for idxs in foe_units.values() {
            let p = w.units[idxs[0]].pos;
            let dh = hex_distance(p, foe_hq);
            if dh == 0 {
                on_hq_cnt += idxs.len();
                near_hq_units += idxs.len();
            } else if dh <= 6 {
                near_hq_units += idxs.len();
                for &k in idxs {
                    if w.units[k].kind == UnitKind::Infantry {
                        outer_hq_str += w.units[k].strength;
                    }
                }
            }
            if dh <= ARTILLERY.range {
                hq_guns += idxs.iter().filter(|&&k| w.units[k].kind == UnitKind::Artillery).count();
            }
        }
        let remembered_hq_guns = known_foe_guns.iter().filter(|&&gp| hex_distance(gp, foe_hq) <= ARTILLERY.range).count();
        let eff_hq_guns = hq_guns.max(remembered_hq_guns);

        // 数学推演空城判定：按引擎固定编制，敌方步兵总数为 per_side - per_side / 5（如 100 档 80 步兵）。
        // hard 至少留 2~6 步兵叠在大本营，recon 留 5~18 步兵在大本营，cqline 留 56 步兵在家；
        // 唯独全军压上流派（dispersed / medium / spearhead / easy / balanced）80 步兵全出，unseen_inf <= 1！
        // 因此当 unseen_inf <= 1 且已知情报中敌大本营附近 0 敌军时，零探视即可 100% 断定敌大本营为空城，先到一翼无需等待立刻直冲夺城！
        let total_foe_inf = (w.per_side_count().max(0) - w.per_side_count().max(0) / 5) as usize;
        let unseen_inf = total_foe_inf.saturating_sub(self.ever_seen_inf.len());
        let known_near_foe_hq = self.intel.values().any(|r| hex_distance(r.pos, foe_hq) <= 6);
        let mathematically_empty_hq = total_foe_inf >= 8 && unseen_inf <= 1 && !known_near_foe_hq && near_hq_units == 0;

        if (hq_empty && near_hq_units == 0) || mathematically_empty_hq {
            for wg in self.wings.iter_mut() {
                // 一旦通过步兵全员现身推导出敌后 100% 空城，只要侧翼前锋已越过中线（进入敌半场后方无敌区），直接斜插直扑敌空大本营，立省 55+ 回合！
                let passed_mid = wg.members.iter().any(|id| {
                    let u = &w.units[own_id_to_idx[id.as_str()]];
                    fwd * (axial_to_offset(u.pos).0 - w.cols / 2) >= 6 || hex_distance(u.pos, foe_hq) <= 18
                });
                if passed_mid {
                    wg.phase = WingPhase::Strike;
                }
            }
        }

        let any_staged_or_close = self.wings.iter().any(|wg| {
            wg.phase != WingPhase::March
                || wg
                    .members
                    .iter()
                    .any(|id| hex_distance(w.units[own_id_to_idx[id.as_str()]].pos, foe_hq) <= 10)
        });

        if any_staged_or_close {
            let live_wings = self.wings.iter().filter(|wg| wg.members.len() >= 3).count();
            let all_staged = self
                .wings
                .iter()
                .filter(|wg| wg.members.len() >= 3)
                .all(|wg| wg.phase != WingPhase::March);
            let sync_timeout = if w.per_side_count() < 40 { 22 } else { 58 };
            let waited_sync = live_wings <= 1
                || mathematically_empty_hq
                || self
                    .wings
                    .iter()
                    .filter_map(|wg| wg.staged_tick.map(|t| w.tick - t))
                    .max()
                    .unwrap_or(0)
                    >= sync_timeout;

            let pincer_str: f64 = self
                .wings
                .iter()
                .flat_map(|wg| wg.members.iter())
                .map(|id| &w.units[own_id_to_idx[id.as_str()]])
                .filter(|u| hex_distance(u.pos, foe_hq) <= 24)
                .map(|u| u.strength)
                .sum();

            let heavy_turtle = !hq_empty
                && pincer_str > 0.0
                && ((outer_hq_str > pincer_str * 1.10 && eff_hq_guns >= 4)
                    || (eff_hq_guns >= 6 && outer_hq_str + (on_hq_cnt as f64) * 50.0 + (eff_hq_guns as f64) * 60.0 > pincer_str * 1.30));

            for wg in self.wings.iter_mut() {
                if wg.members.is_empty() {
                    continue;
                }
                if heavy_turtle && wg.phase != WingPhase::March {
                    wg.phase = WingPhase::Clamp;
                } else if wg.phase == WingPhase::Clamp && (!heavy_turtle || self.breaker_assault) {
                    wg.phase = WingPhase::Strike;
                } else if wg.phase == WingPhase::Stage && (all_staged || waited_sync || (hq_empty && near_hq_units == 0)) {
                    wg.phase = WingPhase::Strike;
                }
            }
        }

        // 3. 逐翼执行：行军途中严格不恋战，只清紧贴正前方挡路敌军！
        let mut strike_units: Vec<usize> = Vec::new();
        let mut any_clamp = false;

        for fi in 0..self.wings.len() {
            let phase = self.wings[fi].phase;
            let base_row = self.wings[fi].base_row;
            let inward = self.wings[fi].inward;
            match phase {
                WingPhase::March | WingPhase::Stage => {
                    let (wp, vertical) = self.wings[fi].route[self.wings[fi].step];
                    let members = self.wings[fi].members.clone();
                    // 若极边航道内（距地图边 <= 3 行）正前方紧贴着无炮掩护的敌方绕后阻截兵，相邻尖兵统一集火最残血的一格并侧移散开夹击（绝不追出极边 4 行外！）
                    let mut corridor_blocks: Vec<Axial> = Vec::new();
                    for id in &members {
                        let ui = own_id_to_idx[id.as_str()];
                        for nb in w.units[ui].pos.neighbors() {
                            if g.cell(nb).is_some_and(|c| foe_cnt[c] > 0) {
                                let (_, br) = axial_to_offset(nb);
                                let in_corridor = if inward == 1 { br <= 3 } else { br >= w.rows - 4 };
                                if in_corridor && hex_distance(nb, foe_hq) > 14 && !corridor_blocks.contains(&nb) {
                                    corridor_blocks.push(nb);
                                }
                            }
                        }
                    }
                    corridor_blocks.sort_by_key(|&b| {
                        let c = g.cell(b).unwrap();
                        let s: f64 = foe_units[&c].iter().map(|&x| w.units[x].strength).sum();
                        (s as i32, b.q, b.r)
                    });
                    let prio_blk = corridor_blocks.first().copied();
                    let mut side_claimed: HashSet<Axial> = HashSet::new();

                    for (k, id) in members.iter().enumerate() {
                        let ui = own_id_to_idx[id.as_str()];
                        let u = &w.units[ui];
                        let (lat, depth) = ((k as i32) % LANE_WIDTH, (k as i32) / LANE_WIDTH);
                        let (wc, wr) = axial_to_offset(wp);
                        let (sc, sr) = if vertical {
                            (edge - fwd * lat, wr - inward * depth)
                        } else {
                            (wc - fwd * depth, base_row + inward * lat)
                        };
                        let slot = offset_to_axial(sc.clamp(0, w.cols - 1), sr.clamp(0, w.rows - 1));

                        // 优先集火同一走廊阻路格；若同格挤了 >=2 友军则横移到走廊内同样贴着该敌格的空邻格打夹击
                        let my_blk = prio_blk
                            .filter(|&pb| hex_distance(u.pos, pb) == 1 && hex_distance(pb, slot) <= hex_distance(u.pos, slot))
                            .or_else(|| {
                                u.pos
                                    .neighbors()
                                    .into_iter()
                                    .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] > 0) && hex_distance(b, slot) < hex_distance(u.pos, slot))
                                    .min_by_key(|&b| {
                                        let c = g.cell(b).unwrap();
                                        let s: f64 = foe_units[&c].iter().map(|&x| w.units[x].strength).sum();
                                        (s as i32, b.q, b.r)
                                    })
                            });
                        if let Some(blk) = my_blk {
                            let uc = g.cell(u.pos).unwrap();
                            if own_cnt[uc] >= 2 {
                                if let Some(alt) = neighbors_for(u.pos, me).into_iter().find(|&nb| {
                                    let (_, nr) = axial_to_offset(nb);
                                    let ok_row = if inward == 1 { nr <= 4 } else { nr >= w.rows - 5 };
                                    ok_row
                                        && hex_distance(nb, blk) == 1
                                        && g.cell(nb).is_some_and(|nc| foe_cnt[nc] == 0 && own_cnt[nc] == 0)
                                        && !side_claimed.contains(&nb)
                                }) {
                                    side_claimed.insert(alt);
                                    if u.path.first() != Some(&alt) || u.path.len() != 1 {
                                        orders.push(Order { unit: u.id.clone(), path: Some(vec![alt]), ..Default::default() });
                                    }
                                    self.last_dest.remove(&u.id);
                                    continue;
                                }
                            }
                            if u.path.first() != Some(&blk) || u.path.len() != 1 {
                                orders.push(Order { unit: u.id.clone(), path: Some(vec![blk]), ..Default::default() });
                            }
                            self.last_dest.remove(&u.id);
                        } else if u.pos == slot {
                            hold(orders, u);
                            self.last_dest.remove(&u.id);
                        } else {
                            self.go(w, g, foe_cnt, ui, slot, None, orders);
                        }
                    }
                }
                WingPhase::Clamp => {
                    any_clamp = true;
                    let members = self.wings[fi].members.clone();
                    for (k, id) in members.iter().enumerate() {
                        let ui = own_id_to_idx[id.as_str()];
                        let u = &w.units[ui];
                        let near_gun = known_foe_guns.iter().map(|&gp| hex_distance(gp, u.pos)).min().unwrap_or(99);
                        if near_gun <= ARTILLERY.range {
                            if let Some(back) = neighbors_for(u.pos, me)
                                .into_iter()
                                .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                                .max_by_key(|&b| {
                                    let dg = known_foe_guns.iter().map(|&gp| hex_distance(gp, b)).min().unwrap_or(20);
                                    dg * 10 - hex_distance(b, foe_hq)
                                })
                            {
                                if u.path.first() != Some(&back) || u.path.len() != 1 {
                                    orders.push(Order { unit: u.id.clone(), path: Some(vec![back]), ..Default::default() });
                                }
                                self.last_dest.remove(&u.id);
                                continue;
                            }
                        }
                        let perch_r = (foe_hq_row - inward * (11 + (k as i32) / 2)).clamp(1, w.rows - 2);
                        let perch_c = (edge - fwd * ((k as i32) % 2)).clamp(0, w.cols - 1);
                        let perch = offset_to_axial(perch_c, perch_r);
                        if u.pos == perch {
                            hold(orders, u);
                        } else {
                            self.go(w, g, foe_cnt, ui, perch, None, orders);
                        }
                    }
                }
                WingPhase::Strike => {
                    for id in &self.wings[fi].members {
                        strike_units.push(own_id_to_idx[id.as_str()]);
                    }
                }
            }
        }

        // 4. 统一 6 路反堆叠攻城 + 内侧阻援盾墙（大兵力规模下支持每格 3 连 = 1.92x 最高输出 + 正面阻截敌回援预备队！）
        if !strike_units.is_empty() {
            strike_units.sort_by_key(|&i| (hex_distance(w.units[i].pos, foe_hq), i));
            if hq_empty {
                for &ui in &strike_units {
                    self.go(w, g, foe_cnt, ui, foe_hq, None, orders);
                }
                return any_clamp;
            }

            let hq_lead = g
                .cell(foe_hq)
                .and_then(|c| foe_units.get(&c))
                .and_then(|v| v.first().copied());

            let mut siege_slots: Vec<Axial> = foe_hq
                .neighbors()
                .into_iter()
                .filter(|&b| g.inside(b) && g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                .collect();
            siege_slots.sort_by_key(|&b| {
                let tr = hq_lead.map(|l| self.enemy_trench_vs(w, g, l, b)).unwrap_or(0);
                (tr, b.q, b.r)
            });

            // 3 连同格总输出 3 * 0.64 = 1.92 > 2 * 0.82 = 1.64（4 连 1.84 开始下降），大编队时上限设为 3，先铺满 6 方向再叠第 2、第 3 层！
            let slot_cap = if strike_units.len() >= 20 { 3 } else { 2 };
            let mut siege_loads = vec![0i32; siege_slots.len()];
            let mut outer_units: Vec<usize> = Vec::new();

            for &ui in &strike_units {
                let u = &w.units[ui];
                let d = hex_distance(u.pos, foe_hq);
                if d == 1 {
                    if let Some(si) = siege_slots.iter().position(|&s| s == u.pos) {
                        if siege_loads[si] >= slot_cap {
                            if let Some(alt_k) = (0..siege_slots.len())
                                .find(|&k| siege_loads[k] == 0 && hex_distance(u.pos, siege_slots[k]) == 1)
                            {
                                siege_loads[alt_k] += 1;
                                let alt = siege_slots[alt_k];
                                if u.path.first() != Some(&alt) || u.path.len() != 1 {
                                    orders.push(Order { unit: u.id.clone(), path: Some(vec![alt]), ..Default::default() });
                                }
                                self.last_dest.remove(&u.id);
                                continue;
                            }
                        }
                        siege_loads[si] += 1;
                    }
                    if g.cell(foe_hq).is_some_and(|c| foe_cnt[c] > 0) {
                        if u.path.first() != Some(&foe_hq) || u.path.len() != 1 {
                            orders.push(Order { unit: u.id.clone(), path: Some(vec![foe_hq]), ..Default::default() });
                        }
                        self.last_dest.remove(&u.id);
                    } else {
                        self.go(w, g, foe_cnt, ui, foe_hq, None, orders);
                    }
                    continue;
                }

                let pick = (0..siege_slots.len())
                    .filter(|&k| siege_loads[k] < slot_cap)
                    .min_by_key(|&k| siege_loads[k] * 45 + hex_distance(u.pos, siege_slots[k]) * 4 + (k as i32) * 2);
                if let Some(k) = pick {
                    siege_loads[k] += 1;
                    self.go(w, g, foe_cnt, ui, siege_slots[k], None, orders);
                } else {
                    outer_units.push(ui);
                }
            }

            // 外围富余攻城兵力：在敌大本营朝向敌军主力一侧（foe_hq_col - fwd * 2..3）展开阻援盾墙，或清剿 4 格内敌外围护卫！
            if !outer_units.is_empty() {
                let near_hq_foes: Vec<Axial> = foe_units
                    .values()
                    .map(|v| w.units[v[0]].pos)
                    .filter(|&p| p != foe_hq && hex_distance(p, foe_hq) <= 4)
                    .collect();

                let screen_col = (foe_hq_col - fwd * 2).clamp(1, w.cols - 2);
                let mut screen_posts: Vec<Axial> = (-5..=5)
                    .map(|dr| offset_to_axial(screen_col, (foe_hq_row + dr).clamp(1, w.rows - 2)))
                    .filter(|&p| hex_distance(p, foe_hq) >= 2 && g.cell(p).is_some_and(|c| foe_cnt[c] == 0))
                    .collect();
                screen_posts.sort_by_key(|&p| (axial_to_offset(p).1 - foe_hq_row).abs());

                let mut claim_outer: HashMap<Axial, i32> = HashMap::new();
                for (oi, ui) in outer_units.into_iter().enumerate() {
                    let u = &w.units[ui];
                    if let Some(&tgt) = near_hq_foes.iter().min_by_key(|&&p| {
                        let c = g.cell(p).unwrap();
                        let s: f64 = foe_units[&c].iter().map(|&k| w.units[k].strength).sum();
                        hex_distance(p, foe_hq) * 30 + (s as i32) / 4 + hex_distance(u.pos, p) * 6
                    }) {
                        if hex_distance(u.pos, tgt) == 1 {
                            if u.path.first() != Some(&tgt) || u.path.len() != 1 {
                                orders.push(Order { unit: u.id.clone(), path: Some(vec![tgt]), ..Default::default() });
                            }
                            self.last_dest.remove(&u.id);
                        } else if let Some(sl) = neighbors_for(tgt, me)
                            .into_iter()
                            .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0))
                            .min_by_key(|&b| hex_distance(u.pos, b) * 6 + claim_outer.get(&b).copied().unwrap_or(0) * 28)
                        {
                            *claim_outer.entry(sl).or_insert(0) += 1;
                            self.go(w, g, foe_cnt, ui, sl, None, orders);
                        } else {
                            self.go(w, g, foe_cnt, ui, tgt, Some(1), orders);
                        }
                    } else if !screen_posts.is_empty() {
                        let sp = screen_posts[oi % screen_posts.len()];
                        if u.pos == sp {
                            hold(orders, u);
                            self.last_dest.remove(&u.id);
                        } else {
                            self.go(w, g, foe_cnt, ui, sp, None, orders);
                        }
                    } else {
                        self.go(w, g, foe_cnt, ui, foe_hq, Some(2), orders);
                    }
                }
            }
        }

        any_clamp
    }

    /// 二阶段斜行重锤步炮破城（专克铁桶阵、挂机方与双翼拼尽后的决胜局）
    #[allow(clippy::too_many_arguments)]
    fn run_breaker(
        &mut self,
        w: &World,
        me: Faction,
        g: &Grid,
        own_cnt: &[i32],
        foe_cnt: &[i32],
        foe_units: &HashMap<usize, Vec<usize>>,
        known_foe_guns: &[Axial],
        in_sight: impl Fn(Axial) -> bool,
        decided: &mut [bool],
        orders: &mut Vec<Order>,
    ) {
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let my_hq = headquarters(w.cols, w.rows, me);
        let (_, my_hq_row) = axial_to_offset(my_hq);
        let n = (w.cols * w.rows) as usize;

        let own_inf: Vec<usize> = (0..w.units.len())
            .filter(|&i| {
                w.units[i].faction == me
                    && w.units[i].strength > 0.0
                    && w.units[i].kind == UnitKind::Infantry
                    && !decided[i]
            })
            .collect();
        let own_art: Vec<usize> = (0..w.units.len())
            .filter(|&i| {
                w.units[i].faction == me
                    && w.units[i].strength > 0.0
                    && w.units[i].kind == UnitKind::Artillery
                    && !decided[i]
            })
            .collect();

        if foe_units.is_empty() {
            let mut ghosts: Vec<Axial> = self
                .intel
                .iter()
                .filter(|(_, r)| w.tick - r.tick <= INTEL_TTL_TAC)
                .map(|(_, r)| r.pos)
                .collect();
            ghosts.sort_by_key(|a| (a.q, a.r));
            ghosts.dedup();

            let (hq_col, hq_row_f) = axial_to_offset(foe_hq);
            let pref_north = me == Faction::Blue;
            let small_force = own_inf.len() < 18;
            let wing_center = if small_force {
                hq_row_f
            } else if pref_north {
                (w.rows / 4).max(6)
            } else {
                (w.rows * 3 / 4).min(w.rows - 7)
            };
            let goal_of = |p: Axial| -> Axial {
                if let Some(&gh) = ghosts.iter().min_by_key(|&&gh| (hex_distance(p, gh), gh.q, gh.r)) {
                    return gh;
                }
                let (c, r) = axial_to_offset(p);
                if (c - hq_col).abs() <= 4 || hex_distance(p, foe_hq) <= 18 {
                    foe_hq
                } else {
                    // 二阶段破城行军时主动向主攻翼聚拢成重拳，避免 48 行平铺去撞敌军整条深壕！
                    let _ = hq_row_f;
                    let compressed_r = ((r + wing_center * 2) / 3).clamp(4, w.rows - 5);
                    offset_to_axial(hq_col, compressed_r)
                }
            };
            let mut ds: Vec<i32> = own_inf.iter().map(|&i| hex_distance(w.units[i].pos, goal_of(w.units[i].pos))).collect();
            ds.sort_unstable();
            let median = ds.get(ds.len() / 2).copied().unwrap_or(0);
            let art_pos: Vec<Axial> = own_art.iter().map(|&i| w.units[i].pos).collect();
            for &i in &own_inf {
                let u = &w.units[i];
                let goal = goal_of(u.pos);
                let d = hex_distance(u.pos, goal);
                let leashed = !art_pos.is_empty() && art_pos.iter().map(|&a| hex_distance(a, u.pos)).min().unwrap_or(0) >= ART_LEASH;
                if goal != foe_hq && (d + 3 < median || leashed) {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    self.go(w, g, foe_cnt, i, goal, None, orders);
                }
            }
            let inf_pos: Vec<Axial> = own_inf.iter().map(|&i| w.units[i].pos).collect();
            for &i in &own_art {
                let u = &w.units[i];
                let goal = goal_of(u.pos);
                let near_inf = inf_pos.iter().map(|&p| hex_distance(p, u.pos)).min().unwrap_or(i32::MAX);
                let ahead = inf_pos.iter().any(|&p| hex_distance(p, goal) + 2 < hex_distance(u.pos, goal));
                if near_inf <= INF_LEASH && !ahead {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    self.go(w, g, foe_cnt, i, goal, Some(3), orders);
                }
            }
            return;
        }

        let mut foe_hexes: Vec<Axial> = foe_units.values().map(|v| w.units[v[0]].pos).collect();
        foe_hexes.sort_by_key(|a| (a.q, a.r));
        let foe_adj = |a: Axial| -> i32 {
            a.neighbors()
                .iter()
                .filter(|&&b| g.cell(b).is_some_and(|c| foe_cnt[c] > 0))
                .count() as i32
        };

        let edist = bfs(g, foe_hexes.iter().copied());
        let adist = bfs(g, own_art.iter().map(|&i| w.units[i].pos));
        let idist = bfs(g, own_inf.iter().map(|&i| w.units[i].pos));
        let dist_of = |a: Axial| g.cell(a).map(|c| edist[c]).unwrap_or(i32::MAX);
        let art_dist = |a: Axial| g.cell(a).map(|c| adist[c]).unwrap_or(i32::MAX);
        let has_art = !own_art.is_empty();
        let gun_reach = |e: Axial| {
            own_art.iter().any(|&i| {
                let d = hex_distance(w.units[i].pos, e);
                (2..=ARTILLERY.range).contains(&d)
            })
        };

        // 选敌炮覆盖最少、孤立度最高的敌战线一端翼尖作为斜行重锤突破锚点
        let pref_north = me == Faction::Blue;
        let focus_anchor = {
            let keep = self.focus_anchor.and_then(|(anc, t)| {
                (foe_hexes.iter().any(|&e| hex_distance(e, anc) <= 3) && w.tick - t < 16).then_some(anc)
            });
            if let Some(anc) = keep {
                anc
            } else {
                let best_e = foe_hexes
                    .iter()
                    .copied()
                    .max_by(|&a, &b| {
                        let sc = |e: Axial| -> f64 {
                            let (_, er) = axial_to_offset(e);
                            let wing = if pref_north { (my_hq_row - er) as f64 * 1.8 } else { (er - my_hq_row) as f64 * 1.8 };
                            let local = foe_hexes.iter().filter(|&&x| hex_distance(x, e) <= 3).count() as f64;
                            let eguns = known_foe_guns.iter().filter(|&&gp| hex_distance(gp, e) <= ARTILLERY.range).count() as f64;
                            wing - local * 6.0 - eguns * 5.0 + if e == foe_hq { 80.0 } else { 0.0 }
                        };
                        sc(a).total_cmp(&sc(b))
                    })
                    .unwrap_or(foe_hq);
                self.focus_anchor = Some((best_e, w.tick));
                best_e
            }
        };

        if !self.breaker_assault {
            let ready = own_inf
                .iter()
                .filter(|&&i| dist_of(w.units[i].pos) <= STAGE_DIST + 2 || hex_distance(w.units[i].pos, focus_anchor) <= 8)
                .count();
            let contact_cnt = own_inf.iter().filter(|&&i| dist_of(w.units[i].pos) <= 1).count();
            let guns_ready = own_art.iter().filter(|&&i| dist_of(w.units[i].pos) <= ARTILLERY.range).count();
            let elapsed = self.breaker_start_tick.map(|t| w.tick - t).unwrap_or(0);
            if own_inf.is_empty()
                || (ready * 10 >= own_inf.len() * 6 && (!has_art || guns_ready * 10 >= own_art.len() * 5))
                || contact_cnt * 4 >= own_inf.len().max(1)
                || elapsed >= 60
            {
                self.breaker_assault = true;
            }
        }

        if in_sight(foe_hq) && g.cell(foe_hq).is_some_and(|c| foe_cnt[c] == 0) {
            let mut grabbers: Vec<usize> = own_inf
                .iter()
                .copied()
                .filter(|&i| !decided[i] && hex_distance(w.units[i].pos, foe_hq) <= 18)
                .collect();
            grabbers.sort_by_key(|&i| (hex_distance(w.units[i].pos, foe_hq), i));
            for i in grabbers.into_iter().take(3) {
                decided[i] = true;
                self.go(w, g, foe_cnt, i, foe_hq, None, orders);
            }
        }

        let atk_of = |i: usize| {
            let u = &w.units[i];
            let pen = stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));
            tpl(u.kind).attack * melee_ratio(u) * pen
        };
        let contact: Vec<usize> = own_inf.iter().copied().filter(|&i| !decided[i] && dist_of(w.units[i].pos) == 1).collect();
        let mut taken = vec![false; n];
        let mut by_hex: HashMap<usize, Vec<usize>> = HashMap::new();
        for &i in &contact {
            by_hex.entry(g.cell(w.units[i].pos).unwrap()).or_default().push(i);
        }
        let mut stack_cells: Vec<usize> = by_hex.keys().copied().collect();
        stack_cells.sort_unstable();
        for c in stack_cells {
            let mut v = by_hex[&c].clone();
            if v.len() < 2 {
                continue;
            }
            v.sort_by(|&a, &b| w.units[b].strength.total_cmp(&w.units[a].strength).then(a.cmp(&b)));
            let here = w.units[v[0]].pos;
            let targets: Vec<Axial> = here.neighbors().into_iter().filter(|&b| g.cell(b).is_some_and(|x| foe_cnt[x] > 0)).collect();
            for &i in &v[1..] {
                let mut best: Option<(i32, Axial)> = None;
                for nb in neighbors_for(here, me) {
                    let Some(nc) = g.cell(nb) else { continue };
                    if foe_cnt[nc] > 0 || own_cnt[nc] > 0 || taken[nc] {
                        continue;
                    }
                    let shared = nb.neighbors().iter().filter(|x| targets.contains(x)).count() as i32;
                    if shared == 0 {
                        continue;
                    }
                    let sc = shared * 12 - (foe_adj(nb) - shared).max(0) * 4;
                    if best.is_none_or(|b| sc > b.0) {
                        best = Some((sc, nb));
                    }
                }
                if let Some((_, nb)) = best {
                    taken[g.cell(nb).unwrap()] = true;
                    decided[i] = true;
                    let u = &w.units[i];
                    if u.path.first() != Some(&nb) || u.path.len() != 1 {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![nb]), ..Default::default() });
                    }
                    self.last_dest.remove(&u.id);
                }
            }
        }

        let mut by_target: HashMap<Axial, Vec<usize>> = HashMap::new();
        for &i in contact.iter().filter(|&&i| !decided[i]) {
            for b in w.units[i].pos.neighbors() {
                if g.cell(b).is_some_and(|c| foe_cnt[c] > 0) {
                    by_target.entry(b).or_default().push(i);
                }
            }
        }
        let mut melee_targets: Vec<_> = by_target.into_iter().collect();
        melee_targets.sort_by_key(|(a, _)| (a.q, a.r));
        let mut focus: HashMap<Axial, f64> = HashMap::new();
        let mut scores = vec![None; melee_targets.len()];
        loop {
            let mut best = None;
            for (k, (t, attackers)) in melee_targets.iter_mut().enumerate() {
                let (score, dmg) = *scores[k].get_or_insert_with(|| {
                    attackers.retain(|&i| !decided[i]);
                    if attackers.is_empty() {
                        return (0.0, 0.0);
                    }
                    let atts = &*attackers;
                    let defs = &foe_units[&g.cell(*t).unwrap()];
                    let mut dirs: Vec<Axial> = atts.iter().map(|&i| w.units[i].pos).collect();
                    dirs.sort_by_key(|a| (a.q, a.r));
                    dirs.dedup();
                    let flank = 1.0 + 0.2 * (dirs.len() as f64 - 1.0);
                    let power: f64 = atts.iter().map(|&i| atk_of(i) * flank).sum();
                    let att_def: f64 = atts.iter().map(|&i| tpl(w.units[i].kind).defense * melee_ratio(&w.units[i])).sum();
                    let lead = *defs.iter().max_by(|&&a, &&b| w.units[a].strength.total_cmp(&w.units[b].strength)).unwrap();
                    let eff_def = tpl(w.units[lead].kind).defense * melee_ratio(&w.units[lead]);
                    let def_pen = stack_attack_efficiency(defs.len() as i32);
                    let covered = gun_reach(*t);
                    let pin = if covered { SUPPRESSED_RETURN_FIRE } else { 1.0 };
                    let def_fire: f64 = defs.iter().map(|&d| tpl(w.units[d].kind).attack * melee_ratio(&w.units[d]) * def_pen * pin).sum();
                    let trench_mult: f64 = dirs.iter().map(|&p| entrench_factor(self.enemy_trench_vs(w, g, lead, p))).sum::<f64>()
                        / dirs.len() as f64;
                    let dmg = casualties(power, eff_def) * trench_mult;
                    let back = casualties(def_fire, att_def);
                    if covered && trench_mult < 0.75 && dmg < w.units[lead].strength && dmg < 14.0 && dmg < back * 2.0 {
                        return (0.0, 0.0);
                    }
                    let kill = if dmg >= w.units[lead].strength { 35.0 } else { 0.0 };
                    let art_b = if w.units[lead].kind == UnitKind::Artillery { 1.6 } else { 1.0 };
                    (dmg * art_b - 0.6 * back + kill, dmg)
                });
                if score > 0.0 && best.is_none_or(|(_, high, _)| score > high) {
                    best = Some((k, score, dmg));
                }
            }
            let Some((k, _, dmg)) = best else { break };
            let (t, atts) = &melee_targets[k];
            focus.insert(*t, dmg);
            for &i in atts {
                decided[i] = true;
                let u = &w.units[i];
                if u.path.first() != Some(t) || u.path.len() != 1 {
                    orders.push(Order { unit: u.id.clone(), path: Some(vec![*t]), ..Default::default() });
                }
                self.last_dest.remove(&u.id);
                for b in u.pos.neighbors() {
                    if let Ok(j) = melee_targets.binary_search_by_key(&(b.q, b.r), |(p, _)| (p.q, p.r)) {
                        scores[j] = None;
                    }
                }
            }
        }
        for &i in &contact {
            if !decided[i] {
                decided[i] = true;
                hold(orders, &w.units[i]);
                self.last_dest.remove(&w.units[i].id);
            }
        }

        let mut free_inf: Vec<usize> = own_inf.iter().copied().filter(|&i| !decided[i]).collect();
        free_inf.sort_by_key(|&i| (hex_distance(w.units[i].pos, focus_anchor), dist_of(w.units[i].pos), i));
        let mut dirs_on = vec![0i32; n];
        if !self.breaker_assault {
            let mut ds: Vec<i32> = free_inf.iter().map(|&i| dist_of(w.units[i].pos)).collect();
            ds.sort_unstable();
            let median = ds.get(ds.len() / 2).copied().unwrap_or(0);
            for &i in &free_inf {
                let u = &w.units[i];
                let d = dist_of(u.pos);
                let leashed = has_art && art_dist(u.pos) >= ART_LEASH;
                if d <= STAGE_DIST || d + 2 < median || leashed {
                    hold(orders, u);
                    self.last_dest.remove(&u.id);
                } else {
                    let goal = foe_hexes
                        .iter()
                        .copied()
                        .min_by_key(|&e| hex_distance(u.pos, e) * 2 + hex_distance(e, focus_anchor) * 2)
                        .unwrap_or(focus_anchor);
                    self.go(w, g, foe_cnt, i, goal, Some(STAGE_DIST), orders);
                }
            }
        } else {
            let mut slot_claim = vec![0i32; n];
            for &i in &contact {
                let p = w.units[i].pos;
                slot_claim[g.cell(p).unwrap()] += 1;
                for b in p.neighbors() {
                    if let Some(c) = g.cell(b).filter(|&c| foe_cnt[c] > 0) {
                        dirs_on[c] += 1;
                    }
                }
            }
            let mut foe_val = vec![0.0f64; n];
            for &e in &foe_hexes {
                let c = g.cell(e).unwrap();
                let units = &foe_units[&c];
                let strength: f64 = units.iter().map(|&k| w.units[k].strength).sum();
                let is_art = units.iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
                let cover = if !has_art { 0.0 } else if art_dist(e) <= ARTILLERY.range { 25.0 } else { -20.0 };
                let guard = if has_art && art_dist(e) <= GUARD_RADIUS { 90.0 } else { 0.0 };
                let d_anc = hex_distance(e, focus_anchor);
                let hammer = if d_anc <= 6 { 52.0 - d_anc as f64 * 4.0 } else { -12.0 };
                foe_val[c] = 40.0 - 9.0 * (foe_adj(e) as f64) - 0.12 * strength
                    + if is_art { 35.0 } else { 0.0 }
                    + cover
                    + guard
                    + hammer
                    + if e == foe_hq { 125.0 } else { 0.0 };
            }
            let mut slots: Vec<Axial> = Vec::new();
            let near_anchor_foes: Vec<Axial> = foe_hexes
                .iter()
                .copied()
                .filter(|&e| {
                    hex_distance(e, focus_anchor) <= 11
                        || e == foe_hq
                        || (has_art && art_dist(e) <= GUARD_RADIUS + 1)
                        || hex_distance(e, my_hq) <= 12
                })
                .collect();
            let slot_sources = if near_anchor_foes.is_empty() { &foe_hexes } else { &near_anchor_foes };
            for &e in slot_sources {
                for b in e.neighbors() {
                    if g.cell(b).is_some_and(|c| foe_cnt[c] == 0) {
                        slots.push(b);
                    }
                }
            }
            slots.sort_by_key(|a| (a.q, a.r));
            slots.dedup();
            let slots: Vec<_> = slots
                .into_iter()
                .map(|s| {
                    let c = g.cell(s).unwrap();
                    let enemies: Vec<(usize, f64)> = s
                        .neighbors()
                        .into_iter()
                        .filter_map(|b| {
                            let bc = g.cell(b).filter(|&bc| foe_cnt[bc] > 0)?;
                            let lead = foe_units[&bc][0];
                            let tr = self.enemy_trench_vs(w, g, lead, s);
                            let bonus = ((w.units[lead].entrench - tr).max(0) as f64) * 0.10;
                            Some((bc, bonus))
                        })
                        .collect();
                    let danger = (enemies.len() as i32 - 1).max(0) as f64 * 12.0;
                    (s, c, enemies, danger)
                })
                .collect();

            for &i in &free_inf {
                let u = &w.units[i];
                let mut best: Option<(f64, Axial, usize, usize)> = None;
                for &(s, c, ref enemies, danger) in &slots {
                    let d = hex_distance(u.pos, s);
                    if d > SLOT_RADIUS + 8 {
                        continue;
                    }
                    let mut tv = f64::MIN;
                    let mut tgt = c;
                    for &(ec, tb) in enemies {
                        let v = foe_val[ec] + 18.0 * (dirs_on[ec] as f64) + tb;
                        if v > tv {
                            tv = v;
                            tgt = ec;
                        }
                    }
                    let sc = tv - danger - (slot_claim[c] as f64) * 35.0 - 5.2 * (d as f64);
                    if best.is_none_or(|b| sc > b.0) {
                        best = Some((sc, s, c, tgt));
                    }
                }
                match best {
                    Some((_, s, c, tgt)) => {
                        if slot_claim[c] == 0 {
                            dirs_on[tgt] += 1;
                        }
                        slot_claim[c] += 1;
                        self.go(w, g, foe_cnt, i, s, None, orders);
                    }
                    None => self.go(w, g, foe_cnt, i, focus_anchor, Some(1), orders),
                }
            }
        }

        // 二阶段炮兵跟进与精确集火
        let artillery_duel = foe_units.values().flatten().all(|&i| w.units[i].kind == UnitKind::Artillery);
        let duel_started = artillery_duel && own_art.iter().any(|&i| dist_of(w.units[i].pos) <= ARTILLERY.range);
        let mut gun_moves = vec![false; n];
        let mut remaining_hp: HashMap<usize, f64> = HashMap::new();
        let mut hex_bombarded: HashSet<Axial> = HashSet::new();
        for &i in &own_art {
            let u = &w.units[i];
            let d = dist_of(u.pos);
            let foe_inf_near = foe_hexes.iter().any(|&e| {
                hex_distance(e, u.pos) <= ART_RETREAT
                    && foe_units[&g.cell(e).unwrap()].iter().any(|&k| w.units[k].kind == UnitKind::Infantry)
            });
            if foe_inf_near {
                if let Some(b) = neighbors_for(u.pos, me)
                    .into_iter()
                    .filter(|&b| g.cell(b).is_some_and(|c| foe_cnt[c] == 0 && edist[c] >= d))
                    .max_by_key(|&b| {
                        let c = g.cell(b).unwrap();
                        edist[c] * 10 - idist[c].min(40) * 4 - own_cnt[c] * 6
                    })
                {
                    if u.path.first() != Some(&b) || u.path.len() != 1 {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![b]), ..Default::default() });
                    }
                    self.last_dest.remove(&u.id);
                    continue;
                }
            }

            let my_atk = tpl(u.kind).attack
                * ranged_ratio(u)
                * stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));
            // 若该炮远离主攻翼尖 focus_anchor（>12 格）且射程内没有敌炮或正在近战的格子，则优先向主攻翼尖靠拢集中全部 20 门火炮！
            let far_from_hammer = hex_distance(u.pos, focus_anchor) > ARTILLERY.range + 2;
            let mut best: Option<(f64, Axial)> = None;
            if d <= ARTILLERY.range {
                for &e in &foe_hexes {
                    let dd = hex_distance(u.pos, e);
                    if dd < 2 || dd > ARTILLERY.range {
                        continue;
                    }
                    let ec = g.cell(e).unwrap();
                    let units = &foe_units[&ec];
                    let is_e_art = units.iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
                    if far_from_hammer && !is_e_art && !focus.contains_key(&e) && hex_distance(e, focus_anchor) > 10 {
                        continue;
                    }
                    let mut dmg = 0.0;
                    let mut has_art = false;
                    let mut kills = 0;
                    for &k in units {
                        let t = &w.units[k];
                        let rem = remaining_hp.get(&k).copied().unwrap_or(t.strength);
                        if rem <= 0.0 {
                            continue;
                        }
                        let shot = casualties(my_atk, tpl(t.kind).defense * melee_ratio(t)) * entrench_factor_art(t.entrench);
                        dmg += shot.min(rem / 0.90);
                        if shot * 0.90 >= rem {
                            kills += 1;
                        }
                        has_art |= t.kind == UnitKind::Artillery;
                    }
                    if dmg <= 0.0 {
                        continue;
                    }
                    let first = !hex_bombarded.contains(&e);
                    let mut sc = dmg * if has_art { 3.4 } else { 1.0 } + (kills as f64) * 14.0;
                    if focus.contains_key(&e) {
                        sc += if first { 16.0 } else { 3.0 };
                    } else if first && hex_distance(e, focus_anchor) <= 7 {
                        sc += 6.5;
                    }
                    if best.is_none_or(|b| sc > b.0) {
                        best = Some((sc, e));
                    }
                }
            }
            if let Some((_, e)) = best {
                hex_bombarded.insert(e);
                for &k in &foe_units[&g.cell(e).unwrap()] {
                    let t = &w.units[k];
                    let shot = casualties(my_atk, tpl(t.kind).defense * melee_ratio(t)) * entrench_factor_art(t.entrench);
                    *remaining_hp.entry(k).or_insert(t.strength) -= shot * 0.90;
                }
                if u.bombard_target != Some(e) {
                    orders.push(Order { unit: u.id.clone(), bombard: Some(e), ..Default::default() });
                }
                self.last_dest.remove(&u.id);
                continue;
            }
            if duel_started && d > ARTILLERY.range {
                let step = neighbors_for(u.pos, me)
                    .into_iter()
                    .filter_map(|b| {
                        let c = g.cell(b)?;
                        (edist[c] < d && foe_cnt[c] == 0).then_some((b, c))
                    })
                    .min_by_key(|&(b, c)| (own_cnt[c] + i32::from(gun_moves[c]), u.path.first() != Some(&b)));
                if let Some((b, c)) = step {
                    gun_moves[c] = true;
                    if u.path.first() != Some(&b) || u.path.len() != 1 {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![b]), ..Default::default() });
                    }
                    self.last_dest.remove(&u.id);
                    continue;
                }
            }
            if hex_distance(u.pos, focus_anchor) > ART_STANDOFF {
                self.go(w, g, foe_cnt, i, focus_anchor, Some(ART_STANDOFF), orders);
            } else if d > ART_STANDOFF {
                let goal = nearest_foe(&foe_hexes, u.pos);
                self.go(w, g, foe_cnt, i, goal, Some(ART_STANDOFF), orders);
            } else {
                hold(orders, u);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn go(
        &mut self,
        w: &World,
        g: &Grid,
        foe_cnt: &[i32],
        i: usize,
        goal: Axial,
        stop_at: Option<i32>,
        orders: &mut Vec<Order>,
    ) {
        let u = &w.units[i];
        if u.pos == goal {
            hold(orders, u);
            return;
        }
        if let Some(k) = stop_at {
            if hex_distance(u.pos, goal) <= k {
                hold(orders, u);
                return;
            }
        }
        if let Some(&(d, t)) = self.last_dest.get(&u.id) {
            let blocked = u.path.iter().take(2).any(|&a| g.cell(a).is_some_and(|c| foe_cnt[c] > 0));
            if d == goal && !u.path.is_empty() && !blocked && w.tick - t < 4 {
                return;
            }
        }

        let preserve_step = if u.move_progress > 0 && !u.path.is_empty() {
            let s0 = u.path[0];
            let s0_free = g.cell(s0).is_some_and(|c| foe_cnt[c] == 0);
            if s0_free && hex_distance(s0, goal) < hex_distance(u.pos, goal) && stop_at.is_none_or(|k| hex_distance(s0, goal) >= k) {
                Some(s0)
            } else {
                None
            }
        } else {
            None
        };

        let start = preserve_step.unwrap_or(u.pos);
        let (mut path, reached_goal) = if start == goal {
            (Vec::new(), true)
        } else {
            self.astar.find(g, foe_cnt, start, goal)
        };
        if let Some(s0) = preserve_step {
            path.insert(0, s0);
        }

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

fn bfs(g: &Grid, sources: impl Iterator<Item = Axial>) -> Vec<i32> {
    let mut dist = vec![i32::MAX; (g.cols * g.rows) as usize];
    let mut queue = VecDeque::new();
    for a in sources {
        if let Some(c) = g.cell(a) {
            if dist[c] != 0 {
                dist[c] = 0;
                queue.push_back(a);
            }
        }
    }
    while let Some(a) = queue.pop_front() {
        let d = dist[g.cell(a).unwrap()];
        for b in a.neighbors() {
            if let Some(c) = g.cell(b) {
                if dist[c] == i32::MAX {
                    dist[c] = d + 1;
                    queue.push_back(b);
                }
            }
        }
    }
    dist
}

#[inline]
fn hold(orders: &mut Vec<Order>, u: &Unit) {
    if !u.path.is_empty() || u.bombard_target.is_some() {
        orders.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
    }
}

#[inline]
fn nearest_foe(foe_hexes: &[Axial], from: Axial) -> Axial {
    *foe_hexes
        .iter()
        .min_by_key(|&&e| (hex_distance(from, e), e.q, e.r))
        .unwrap()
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
            self.positions = (0..n as i32)
                .map(|c| offset_to_axial(c % grid.cols, c / grid.cols))
                .collect();
            self.neighbors = self
                .positions
                .iter()
                .map(|a| a.neighbors().map(|b| grid.cell(b)))
                .collect();
            self.step_cost.resize(n, 0);
            self.g.resize(n, 0);
            self.from.resize(n, -1);
            self.stamp.resize(n, 0);
        }
        for (cost, &count) in self.step_cost.iter_mut().zip(own_cnt) {
            *cost = 10 + count * 3;
        }
        for (c, _) in foe_cnt.iter().enumerate().filter(|&(_, &count)| count > 0) {
            for &b in self.neighbors[c].iter().flatten() {
                self.step_cost[b] += 4;
            }
        }
    }

    fn find(&mut self, grid: &Grid, foe_cnt: &[i32], start: Axial, goal: Axial) -> (Vec<Axial>, bool) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.stamp.fill(0);
            self.epoch = 1;
        }
        let (Some(sc), Some(gc)) = (grid.cell(start), grid.cell(goal)) else {
            return (Vec::new(), false);
        };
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
        let Some(end) = end else {
            return (Vec::new(), false);
        };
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
