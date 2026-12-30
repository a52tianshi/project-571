//! 新 AI「侦察集中」（id: `recon`）：先侦察、再选薄弱处集中全军打，具体战术交给「合围歼灭」。
//!
//! 战争迷雾下谁先看清对方部署，谁就能以多打少。本 AI 的打法：
//! 1. 侦察：开局抽少量步兵（1/15，3～10 个连）当侦察兵，沿地图上均匀分布的几条航道向敌方推进，
//!    与敌军保持 SCOUT_KEEP 格（在敌视野里、但不进近战），敌人逼近就后退。侦察兵看到的敌军记进情报。
//! 2. 选点：情报够了（见过敌军总数的一半，或敌军逼近主力，或到 SCOUT_DEADLINE 回合），
//!    把地图按行分成条带，统计每条带里见过的敌军兵力，挑有敌军的条带里最薄弱的一条（相邻条带按一半计入，
//!    离己方大本营所在行越远扣分越多），以它为中心划出主攻地段。每 REPLAN 回合重新评估（有惯性）。
//! 3. 集中：战术层（合围歼灭的推进、列阵、冲击、包围、步炮协同）只“看到”主攻地段里的敌军，
//!    外加离己方部队 REVEAL 格内的敌军（真正的威胁不能装看不见）。于是全军都朝主攻地段列阵、冲击，
//!    在那里以多打少；全线冲击开始后地段锁定，不再来回换（实测来回换地段会把冲击打散）。
//! 4. 护家：主力去侧翼集中时，大本营前留一支预备队（1/10 步兵）挖壕；敌军摸进大本营 HQ_GUARD 格内，
//!    预备队先上，不够再从附近主力抽。大本营守军沿用合围歼灭的做法（叠在大本营上据壕固守）。
//! 5. 侦察兵开战后继续当哨兵盯住两翼；所在航道上没有敌军时，沿航道摸到敌方大本营去偷家。
//!    合围歼灭的偷袭小队照常派出（实测关掉它对弱点突破从 8/8 掉到 6/8）。

use crate::encircle::Encircle;
use crate::engine::*;
use std::collections::{HashMap, HashSet};

pub const ID: &str = "recon";
pub const NAME: &str = "侦察集中";

/// 侦察兵：步兵连数的 1/15，3～10 个连。
const SCOUT_SHARE: usize = 15;
const SCOUT_MIN: usize = 3;
const SCOUT_MAX: usize = 10;
/// 侦察兵与最近敌军保持的距离（视野 10，敌步兵射程 2）；近于 SCOUT_KEEP - 2 就后退。
const SCOUT_KEEP: i32 = 7;
/// 情报：见过的敌军达到敌方总数的这么多就选点。
const INTEL_READY: f64 = 0.5;
/// 无论情报如何，到这一回合选点。
const SCOUT_DEADLINE: i32 = 70;
/// 敌军离主力这么近，不再等情报。
const INTEL_CLOSE: i32 = 14;
/// 战略记忆：见过的敌军记多少回合。
const INTEL_MEMORY: i32 = 120;
/// 条带高度（行）与主攻地段半宽（行）。
const BAND_ROWS: i32 = 6;
const SECTOR_HALF: i32 = 7;
/// 冲击前每多少回合重新选地段；新地段要比旧地段薄弱这么多（兵力点）才换。
const REPLAN: i32 = 10;
const REPLAN_MARGIN: f64 = 150.0;
/// 横移每一行扣的分（兵力点）。
const SHIFT_COST: f64 = 15.0;
/// 地段外的敌军离己方部队这么近就让战术层看见。
const REVEAL: i32 = 8;
/// 敌军进入己方大本营这么近，就近抽步兵拦截。
const HQ_GUARD: i32 = 14;
/// 预备队：步兵连数的 1/10（2～12 个连），排在大本营前方 RESERVE_FRONT 列。
const RESERVE_SHARE: usize = 10;
const RESERVE_MIN: usize = 2;
const RESERVE_MAX: usize = 12;
const RESERVE_FRONT: i32 = 4;
/// 残局：离 7 天封顶（MATCH_MAX_TICKS，打满算平局）还剩这么多回合时开始收尾。
const ENDGAME_TICKS: i32 = 960;
/// 残局收尾的门槛：己方兵力超过情报里敌军总数这么多倍才算“明显占优”。
const ENDGAME_RATIO: f64 = 1.35;
/// 组织度不足的连退到离敌军这么远的地方休整（敌步兵射程 2，留一格余量）。
const REST_KEEP: i32 = 3;

/// 见过的敌军：位置、回合、兵力。
#[derive(Clone, Copy)]
struct Seen {
    pos: Axial,
    tick: i32,
    strength: f64,
}

#[derive(Default)]
pub struct Recon {
    tac: Encircle,
    scouts: Vec<String>,
    /// 侦察兵 ID → 航道所在行。
    lanes: HashMap<String, i32>,
    intel: HashMap<String, Seen>,
    /// 主攻地段中心行、评分、选定回合。
    sector: Option<(i32, f64, i32)>,
    /// 上一回合由本层（而不是战术层）下令的连，交还战术层时让它重新寻路。
    overridden: HashSet<String>,
    formed: bool,
    /// 预备队（连 ID → 大本营前的据守位）。
    reserve: HashMap<String, Axial>,
    reserve_formed: bool,
}

struct Grid {
    cols: i32,
    rows: i32,
}

impl Grid {
    fn inside(&self, a: Axial) -> bool {
        let (c, r) = axial_to_offset(a);
        c >= 0 && r >= 0 && c < self.cols && r < self.rows
    }
}

impl Recon {
    pub fn new() -> Recon {
        Recon { tac: Encircle::new(), ..Recon::default() }
    }

    /// 当前阶段（诊断用）："scout"（侦察中）/ "focus"（已选定主攻地段）。
    pub fn phase(&self) -> &'static str {
        if self.sector.is_some() { "focus" } else { "scout" }
    }

    /// 侦察兵（诊断用）。
    pub fn scouts(&self) -> &[String] {
        &self.scouts
    }

    /// 主攻地段中心行（诊断用）。
    pub fn sector_row(&self) -> Option<i32> {
        self.sector.map(|s| s.0)
    }

    pub fn plan(&mut self, w: &World, me: Faction) -> Vec<Order> {
        let g = Grid { cols: w.cols, rows: w.rows };
        let alive = |u: &&Unit| u.strength > 0.0;
        // 溃退中的连、运输队由引擎接管（4.5 / 4.6）：不下命令、不算兵力、不编组、不算堆叠。
        let engine_owned: HashSet<&str> = w.units.iter().filter(|u| u.faction == me && (w.is_routing(&u.id) || !is_combat(u.kind))).map(|u| u.id.as_str()).collect();
        let foes: Vec<&Unit> = w.units.iter().filter(alive).filter(|u| u.faction != me).collect();
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let my_hq = headquarters(w.cols, w.rows, me);
        // 己方向前是列增大（蓝）还是减小（红）
        let fwd = if me == Faction::Blue { 1 } else { -1 };

        // ---- 情报
        for u in &foes {
            self.intel.insert(u.id.clone(), Seen { pos: u.pos, tick: w.tick, strength: u.strength });
        }
        let seen_mask = w.seen_by(me);
        let visible: HashSet<&str> = foes.iter().map(|u| u.id.as_str()).collect();
        let in_sight = |a: Axial| {
            let (c, r) = axial_to_offset(a);
            g.inside(a) && seen_mask[(r * w.cols + c) as usize]
        };
        self.intel.retain(|id, s| visible.contains(id.as_str()) || (!in_sight(s.pos) && w.tick - s.tick <= INTEL_MEMORY));

        // ---- 开局抽侦察兵：按行均匀分配航道，从前排抽
        if !self.formed {
            self.formed = true;
            let mut inf: Vec<&Unit> = w.units.iter().filter(alive).filter(|u| u.faction == me && u.kind == UnitKind::Infantry).collect();
            let want = (inf.len() / SCOUT_SHARE).clamp(SCOUT_MIN, SCOUT_MAX);
            if inf.len() >= want * 6 {
                let lanes: Vec<i32> = (0..want).map(|k| 2 + ((w.rows - 5) as f64 * (k as f64 + 0.5) / want as f64) as i32).collect();
                inf.sort_by_key(|u| (-fwd * axial_to_offset(u.pos).0, u.id.clone()));
                let mut pool: Vec<&Unit> = inf.into_iter().take(want * 4).collect();
                for &lane in &lanes {
                    let Some(k) = (0..pool.len()).min_by_key(|&k| ((axial_to_offset(pool[k].pos).1 - lane).abs(), k)) else { break };
                    let u = pool.remove(k);
                    self.scouts.push(u.id.clone());
                    self.lanes.insert(u.id.clone(), lane);
                }
            }
        }
        let own_ids: HashSet<&str> = w.units.iter().filter(alive).filter(|u| u.faction == me).map(|u| u.id.as_str()).collect();
        self.scouts.retain(|id| own_ids.contains(id.as_str()) && !engine_owned.contains(id.as_str()));
        let scouts = self.scouts.clone();
        let scout_set: HashSet<&str> = scouts.iter().map(|s| s.as_str()).collect();
        let body: Vec<&Unit> = w.units.iter().filter(alive).filter(|u| u.faction == me && !scout_set.contains(u.id.as_str()) && !engine_owned.contains(u.id.as_str())).collect();
        let near_body = |p: Axial| body.iter().map(|u| hex_distance(u.pos, p)).min().unwrap_or(i32::MAX);
        let near_foe = |p: Axial| foes.iter().map(|f| hex_distance(f.pos, p)).min().unwrap_or(i32::MAX);

        // ---- 残局收尾：单局 7 天（2688 回合）封顶、打满算平局（规则 7）。己方明显占优时不能再守着不动，
        //      要盯住敌方大本营所在行、把残敌搜出来打掉（或者占住敌方大本营连守 96 回合）。
        let my_str: f64 = body.iter().map(|u| u.strength).sum();
        let foe_str: f64 = self.intel.values().map(|s| s.strength).sum();
        let endgame = w.tick >= MATCH_MAX_TICKS - ENDGAME_TICKS && my_str > ENDGAME_RATIO * foe_str.max(1.0);

        // ---- 选主攻地段
        if endgame {
            self.sector = Some((axial_to_offset(foe_hq).1, 0.0, w.tick));
        } else if self.sector.is_none() {
            let enemy_total = w.per_side_count().max(1) as f64;
            let close = foes.iter().any(|f| near_body(f.pos) <= INTEL_CLOSE);
            if self.intel.len() as f64 >= INTEL_READY * enemy_total || close || w.tick >= SCOUT_DEADLINE {
                self.choose_sector(w, me, true);
            }
        } else {
            self.choose_sector(w, me, false);
        }

        // ---- 战术层：主力（侦察兵除外）+ 主攻地段里的敌军 + 逼近己方的敌军
        let shown = |f: &Unit| {
            if endgame {
                return true; // 收尾时不挑地段，残敌在哪儿就打哪儿
            }
            let in_sector = self.sector.is_some_and(|(row, _, _)| (axial_to_offset(f.pos).1 - row).abs() <= SECTOR_HALF);
            in_sector || near_body(f.pos) <= REVEAL
        };
        // ---- 休整：组织度低于上限 30% 的连发不起近战（4.5），不派它进攻，让它退下来养（离敌军 REST_KEEP 格、原地待命）。
        //      炮兵的 `morale` 是 10 的组织度，但它不靠近战，照常开火，不算在内。
        let resting: Vec<&Unit> = if endgame {
            Vec::new()
        } else {
            body.iter()
                .copied()
                .filter(|u| matches!(u.kind, UnitKind::Infantry | UnitKind::Cavalry) && u.morale < org_max(u.kind) * ORG_ATTACK_MIN_FRAC && !self.tac.garrison().contains(&u.id))
                .collect()
        };
        let rest_set: HashSet<&str> = resting.iter().map(|u| u.id.as_str()).collect();
        let sub_units: Vec<Unit> = w.units.iter().filter(|u| if u.faction == me { !scout_set.contains(u.id.as_str()) && !engine_owned.contains(u.id.as_str()) && !rest_set.contains(u.id.as_str()) } else { shown(u) }).cloned().collect();
        let mut sub = World::from_units(GameMode::Ext, w.cols, w.rows, w.tick, w.per_side_count(), sub_units, 1, 2);
        sub.terrain = w.terrain.clone();
        for id in self.overridden.drain() {
            self.tac.forget_route(&id);
        }
        let tac_orders = self.tac.plan(&sub, me);

        // ---- 预备队：战术层定下大本营守军之后，从剩下的步兵里抽离大本营最近的，排在大本营前方
        if !self.reserve_formed {
            self.reserve_formed = true;
            let mut inf: Vec<&Unit> = body.iter().copied().filter(|u| u.kind == UnitKind::Infantry && !self.tac.garrison().contains(&u.id)).collect();
            let want = (inf.len() / RESERVE_SHARE).clamp(RESERVE_MIN, RESERVE_MAX);
            if inf.len() >= want * 4 {
                inf.sort_by_key(|u| (hex_distance(u.pos, my_hq), u.id.clone()));
                let (hc, hr) = axial_to_offset(my_hq);
                for (k, u) in inf.into_iter().take(want).enumerate() {
                    let k = k as i32;
                    let off = if k % 2 == 0 { k } else { -k - 1 }; // 0, -2, 2, -4, 4 ...
                    let post = offset_to_axial(hc + fwd * RESERVE_FRONT, (hr + off).clamp(1, w.rows - 2));
                    self.reserve.insert(u.id.clone(), post);
                }
            }
        }
        self.reserve.retain(|id, _| own_ids.contains(id.as_str()));
        let main_inf: Vec<&Unit> = body.iter().copied().filter(|u| u.kind == UnitKind::Infantry && !self.tac.garrison().contains(&u.id) && !self.reserve.contains_key(&u.id)).collect();

        let mut orders: HashMap<String, Order> = tac_orders.into_iter().map(|o| (o.unit.clone(), o)).collect();
        let mut mine: Vec<Order> = Vec::new();

        // ---- 护家：大本营 HQ_GUARD 格内看见敌军，预备队先上，不够再就近抽主力（每个来犯的敌连派 2 个，外加 2 个）；
        //      没有来犯就回据守位挖壕；贴上敌人的连交给战术层去打
        let threats: Vec<Axial> = foes.iter().filter(|f| hex_distance(f.pos, my_hq) <= HQ_GUARD).map(|f| f.pos).collect();
        let reserve: Vec<(&Unit, Axial)> = w.units.iter().filter(alive).filter_map(|u| self.reserve.get(&u.id).map(|&p| (u, p))).collect();
        let mut guards: Vec<&Unit> = Vec::new();
        if !threats.is_empty() {
            let need = threats.len() * 2 + 2;
            guards.extend(reserve.iter().map(|&(u, _)| u));
            if need > guards.len() {
                let mut cand: Vec<&Unit> = main_inf.iter().copied().filter(|u| hex_distance(u.pos, my_hq) <= HQ_GUARD + 8).collect();
                cand.sort_by_key(|u| (threats.iter().map(|&t| hex_distance(t, u.pos)).min().unwrap(), u.id.clone()));
                guards.extend(cand.into_iter().take(need - guards.len()));
            }
        }
        for u in &guards {
            let t = *threats.iter().min_by_key(|&&t| (hex_distance(u.pos, t), t.q, t.r)).unwrap();
            if hex_distance(u.pos, t) <= 1 {
                continue;
            }
            self.overridden.insert(u.id.clone());
            orders.remove(&u.id);
            mine.retain(|o| o.unit != u.id);
            let mut p = path_to(&w.terrain, &g, &foes, u.pos, t);
            if p.last() == Some(&t) {
                p.pop();
            }
            push_path(&mut mine, u, p);
        }
        if threats.is_empty() {
            for &(u, post) in &reserve {
                if near_foe(u.pos) <= 3 {
                    continue;
                }
                self.overridden.insert(u.id.clone());
                orders.remove(&u.id);
                if u.pos == post { hold(&mut mine, u) } else { push_path(&mut mine, u, path_to(&w.terrain, &g, &foes, u.pos, post)) }
            }
        }

        // ---- 休整的连：离敌军太近就退回 REST_KEEP 格外，站住了就原地待命（组织度每回合回上限的 1.5%）
        for u in &resting {
            if near_foe(u.pos) >= REST_KEEP {
                self.overridden.insert(u.id.clone());
                orders.remove(&u.id);
                mine.retain(|o| o.unit != u.id);
                hold(&mut mine, u);
                continue;
            }
            let best = u.pos.neighbors().into_iter().filter(|&b| g.inside(b) && near_foe(b) >= REST_KEEP).min_by_key(|&b| (hex_distance(b, my_hq), b.q, b.r));
            let Some(b) = best else { continue };
            self.overridden.insert(u.id.clone());
            orders.remove(&u.id);
            mine.retain(|o| o.unit != u.id);
            push_path(&mut mine, u, vec![b]);
        }

        // ---- 残局收尾：明显占优却一个敌军也看不见时，别原地守着不动（打满 7 天算平局），
        //      全军向敌方大本营扫过去：搜残敌，到了就占住大本营连守 96 回合。
        if endgame && foes.is_empty() {
            for u in body.iter().filter(|u| !self.tac.garrison().contains(&u.id) && !self.reserve.contains_key(&u.id)) {
                self.overridden.insert(u.id.clone());
                orders.remove(&u.id);
                mine.retain(|o| o.unit != u.id);
                if u.pos == foe_hq {
                    hold(&mut mine, u);
                    continue;
                }
                let mut p = path_to(&w.terrain, &g, &foes, u.pos, foe_hq);
                p.truncate(8);
                push_path(&mut mine, u, p);
            }
        }

        // ---- 侦察兵
        for id in self.scouts.clone() {
            let Some(u) = w.units.iter().find(|u| u.id == id) else { continue };
            let lane = self.lanes.get(&id).copied().unwrap_or(w.rows / 2);
            let (hq_col, _) = axial_to_offset(foe_hq);
            let d = near_foe(u.pos);
            let hq_free = in_sight(foe_hq) && !foes.iter().any(|f| f.pos == foe_hq);
            if hex_distance(u.pos, foe_hq) <= 4 && hq_free {
                push_path(&mut mine, u, path_to(&w.terrain, &g, &foes, u.pos, foe_hq));
                continue;
            }
            if d < SCOUT_KEEP - 2 {
                // 后退：往远离最近敌军、尽量留在航道上的邻格走
                let best = u.pos.neighbors().into_iter().filter(|&b| g.inside(b) && near_foe(b) > d).min_by_key(|&b| ((axial_to_offset(b).1 - lane).abs() - 3 * near_foe(b), b.q, b.r));
                match best {
                    Some(b) => push_path(&mut mine, u, vec![b]),
                    None => hold(&mut mine, u),
                }
                continue;
            }
            if d < SCOUT_KEEP {
                hold(&mut mine, u);
                continue;
            }
            // 沿航道前进；到了敌大本营所在列就折向大本营
            let (c, r) = axial_to_offset(u.pos);
            let goal = if (c - hq_col).abs() <= 2 { foe_hq } else if (r - lane).abs() > 1 { offset_to_axial(c + fwd * 2, lane) } else { offset_to_axial(hq_col, lane) };
            let mut p = path_to(&w.terrain, &g, &foes, u.pos, goal);
            // 不走进敌人 SCOUT_KEEP 格内
            if let Some(k) = p.iter().position(|&a| near_foe(a) < SCOUT_KEEP) {
                p.truncate(k);
            }
            p.truncate(3);
            push_path(&mut mine, u, p);
        }

        let mut out: Vec<Order> = orders.into_values().collect();
        out.extend(mine);
        out.sort_by(|a, b| a.unit.cmp(&b.unit));
        out
    }

    /// 按条带统计见过的敌军兵力，在有敌军的条带里挑最薄弱、离己方大本营所在行不太远的一条。
    /// `first` 为真时直接选定；否则每 REPLAN 回合重新评估，新地段明显更好才换。
    fn choose_sector(&mut self, w: &World, me: Faction, first: bool) {
        if let Some((_, _, t)) = self.sector {
            if w.tick - t < REPLAN || self.tac.assault_started() {
                return;
            }
        }
        let bands = ((w.rows + BAND_ROWS - 1) / BAND_ROWS).max(1) as usize;
        let mut e = vec![0.0f64; bands];
        for s in self.intel.values() {
            let b = ((axial_to_offset(s.pos).1 / BAND_ROWS) as usize).min(bands - 1);
            e[b] += s.strength;
        }
        let hq_row = axial_to_offset(headquarters(w.cols, w.rows, me)).1;
        let center = |b: usize| (b as i32 * BAND_ROWS + BAND_ROWS / 2).clamp(SECTOR_HALF / 2, w.rows - 1 - SECTOR_HALF / 2);
        let score = |b: usize| {
            let mut s = e[b];
            if b > 0 { s += 0.5 * e[b - 1]; }
            if b + 1 < bands { s += 0.5 * e[b + 1]; }
            s + SHIFT_COST * (center(b) - hq_row).abs() as f64
        };
        let candidates: Vec<usize> = (0..bands).filter(|&b| e[b] > 0.0).collect();
        let Some(best) = candidates.iter().copied().min_by(|&a, &b| score(a).total_cmp(&score(b)).then(a.cmp(&b))) else {
            // 情报里没有敌军：主攻地段对准敌方大本营所在行
            let row = axial_to_offset(headquarters(w.cols, w.rows, me.enemy())).1;
            if first || self.sector.is_some() {
                self.sector = Some((row, 0.0, w.tick));
            }
            return;
        };
        let new = (center(best), score(best), w.tick);
        match self.sector {
            Some((row, _, _)) if !first => {
                let ob = ((row / BAND_ROWS) as usize).min(bands - 1);
                let keep = e[ob] > 0.0 && score(ob) - new.1 < REPLAN_MARGIN;
                self.sector = Some(if keep { (row, score(ob), w.tick) } else { new });
            }
            _ => self.sector = Some(new),
        }
    }
}

fn hold(orders: &mut Vec<Order>, u: &Unit) {
    if !u.path.is_empty() || u.bombard_target.is_some() {
        orders.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
    }
}

fn push_path(orders: &mut Vec<Order>, u: &Unit, path: Vec<Axial>) {
    if path.is_empty() {
        hold(orders, u);
    } else if u.path.first() != path.first() || u.path.len() < path.len().min(2) {
        orders.push(Order { unit: u.id.clone(), path: Some(path), ..Default::default() });
    }
}

/// 简单的直线逐格寻路：每步走到离目标最近、且不是敌占格的邻格（行军用，战斗寻路由战术层负责）。
fn path_to(t: &Terrain, g: &Grid, foes: &[&Unit], from: Axial, goal: Axial) -> Vec<Axial> {
    let occupied: HashSet<Axial> = foes.iter().map(|f| f.pos).collect();
    let mut path = Vec::new();
    let mut cur = from;
    let mut seen = HashSet::new();
    seen.insert(cur);
    for _ in 0..12 {
        if cur == goal {
            break;
        }
        let next = cur.neighbors().into_iter().filter(|&b| g.inside(b) && !t.cliff(cur, b) && !occupied.contains(&b) && !seen.contains(&b)).min_by_key(|&b| (hex_distance(b, goal), b.q, b.r));
        let Some(b) = next else { break };
        if hex_distance(b, goal) >= hex_distance(cur, goal) && path.len() > 2 {
            break;
        }
        seen.insert(b);
        path.push(b);
        cur = b;
    }
    path
}
