//! 新 AI「合围歼灭」（id: `encircle`）：独立实现，只读局面、输出命令，不依赖也不改动内置五个流派的代码。
//!
//! 依据的规则事实（见 engine.rs 结算部分）：
//! - 近战伤害非线性：攻击力超过防御的部分按 0.38 计伤，低于防御只按 0.14；每多一个进攻方向再 +20%。
//!   一个连单打一个连每回合约 1 点，多方向围攻一格能到几十点。
//! - 守军的反击由全部进攻者平摊；人越多、方向越多，进攻越便宜。
//!
//! 因此本 AI 的打法：
//! 1. 同步接敌：远距离时按整条战线推进，冒头的连原地等主力；在敌步兵火力外列阵，多数就位后全线冲击。
//! 2. 凑方向围攻：每个连去抢“攻击位”（与敌格相邻的空格）；某敌格周围己方占的方向越多，它的攻击位越值钱，
//!    自然形成包围圈；优先孤立、缺少友邻支援的敌格。
//! 3. 集中打击：贴敌的连先算交换比，把相邻部队集中到少数能打死的目标上；交换比不利就固守。
//! 4. 炮兵：按预期伤害逐门分配火力，优先敌炮兵与己方正在围攻的格子，算到能打死就换目标；敌军逼近就后撤。
//! 5. 步炮协同：
//!    - 不脱节：步兵不走出己方炮兵的掩护范围（离最近己方炮兵超过 ART_LEASH 就停下等炮）；炮兵离步兵太远就跟上；
//!    - 炮兵到位才冲击：全线冲击要等多数炮兵已能打到敌军；
//!    - 打开缺口：列阵时炮火集中在己方步兵即将进攻的敌格（离己方战线最近的敌军），冲击时集中在己方正在合围的敌格；
//!      步兵也优先进攻己方炮兵够得着的敌格；
//!    - 护炮：敌军摸到己方炮阵 5 格内，附近步兵优先回援；敌步兵 3 格内炮兵向己方步兵方向后撤；
//!    - 炮比敌方少时不开进敌炮射程；己方步兵打光后炮兵原地等敌炮进入射程。
//! 6. 不扎堆：清格推进后进攻者会挤进同一格（只剩一个方向、还吃堆叠惩罚），贴敌堆叠格只留最强的一个连原地打，
//!    其余侧移到相邻空格从新方向夹击；列阵等待时也散开。这一条是实测中提升最大的一条（对弱点突破 2/20 → 16/20）。

use crate::engine::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

pub const ID: &str = "encircle";
pub const NAME: &str = "合围歼灭";

/// 列阵距离：离最近敌军这么远时停下等主力（敌步兵射程 2，留一格余量）。
const STAGE_DIST: i32 = 4;
/// 多少比例的步兵进入列阵距离后全线冲击。
const ASSAULT_READY: f64 = 0.6;
/// 无论是否列阵完毕，到这一回合也开始冲击。
const ASSAULT_DEADLINE: i32 = 160;
/// 攻击位搜索半径（格）。
const SLOT_RADIUS: i32 = 14;
/// 炮兵保持与最近敌军的距离。
const ART_STANDOFF: i32 = 8;
/// 敌步兵进入这么近，炮兵后撤。
const ART_RETREAT: i32 = 3;
/// 步兵离最近己方炮兵不超过这么远（炮兵射程 10，留出余量），否则原地等炮兵跟上。
const ART_LEASH: i32 = 9;
/// 炮兵离最近己方步兵超过这么远就向步兵靠拢。
const INF_LEASH: i32 = 4;
/// 敌军进入己方炮阵这么近，步兵优先回援拦截。
const GUARD_RADIUS: i32 = 5;
const GUARD_BONUS: f64 = 90.0;
/// 多少比例的炮兵能打到敌军，才算炮兵到位。
const ART_READY: f64 = 0.5;

fn casualties(atk: f64, def: f64) -> f64 {
    // 与引擎 compute_casualties 相同的公式（引擎未公开该函数，这里按规则文档复写）
    if atk <= 0.0 {
        return 0.0;
    }
    let raw = if atk <= def { f64::max(1.5, atk * 0.14) } else { f64::max(1.5, def * 0.14 + (atk - def) * 0.38) };
    raw * LETHALITY_FACTOR
}

fn ratio(u: &Unit) -> f64 {
    f64::max(0.25, u.strength / tpl(u.kind).max_strength)
}

/// 跨回合记忆（指挥官进程常驻，可以保留状态）。
#[derive(Default)]
pub struct Encircle {
    assault: bool,
    /// 每个连上次下达的目的地与回合，避免每回合重复寻路。
    last_dest: HashMap<String, (Axial, i32)>,
    astar: AStar,
}

struct Grid {
    cols: i32,
    rows: i32,
}

impl Grid {
    fn cell(&self, a: Axial) -> Option<usize> {
        let (c, r) = axial_to_offset(a);
        if c < 0 || r < 0 || c >= self.cols || r >= self.rows { None } else { Some((r * self.cols + c) as usize) }
    }
}

impl Encircle {
    pub fn new() -> Encircle {
        Encircle::default()
    }

    /// 是否已经发起全线冲击（诊断用）。
    pub fn assault_started(&self) -> bool {
        self.assault
    }

    /// 为 `me` 生成本回合命令。`w` 是指挥官按局面还原的世界（己方部队带路线 / 炮击目标）。
    pub fn plan(&mut self, w: &World, me: Faction) -> Vec<Order> {
        let g = Grid { cols: w.cols, rows: w.rows };
        let n = (w.cols * w.rows) as usize;

        // ---- 占位统计
        let mut own_cnt = vec![0i32; n];
        let mut foe_cnt = vec![0i32; n];
        let mut foe_units: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, u) in w.units.iter().enumerate() {
            if u.strength <= 0.0 {
                continue;
            }
            let Some(c) = g.cell(u.pos) else { continue };
            if u.faction == me {
                own_cnt[c] += 1;
            } else {
                foe_cnt[c] += 1;
                foe_units.entry(c).or_default().push(i);
            }
        }
        if foe_units.is_empty() {
            return Vec::new();
        }
        // 敌格列表（按格去重）
        let mut foe_hexes: Vec<Axial> = foe_units.values().map(|v| w.units[v[0]].pos).collect();
        foe_hexes.sort_by_key(|a| (a.q, a.r));
        let foe_adj = |a: Axial| a.neighbors().iter().filter(|&&b| g.cell(b).is_some_and(|c| foe_cnt[c] > 0)).count() as i32;

        let own_inf: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Infantry).collect();
        let own_art: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Artillery).collect();

        // ---- 距离场（多源 BFS，网格内的 BFS 距离即六角距离）：到最近敌军 / 己方炮兵 / 己方步兵
        let edist = bfs(&g, foe_hexes.iter().copied());
        let adist = bfs(&g, own_art.iter().map(|&i| w.units[i].pos));
        let idist = bfs(&g, own_inf.iter().map(|&i| w.units[i].pos));
        let dist_of = |a: Axial| g.cell(a).map(|c| edist[c]).unwrap_or(i32::MAX);
        let art_dist = |a: Axial| g.cell(a).map(|c| adist[c]).unwrap_or(i32::MAX);
        let has_art = !own_art.is_empty();

        // ---- 何时全线冲击
        if !self.assault {
            let ready = own_inf.iter().filter(|&&i| dist_of(w.units[i].pos) <= STAGE_DIST + 1).count();
            let contact = own_inf.iter().filter(|&&i| dist_of(w.units[i].pos) <= 1).count();
            let guns_ready = own_art.iter().filter(|&&i| dist_of(w.units[i].pos) <= ARTILLERY.range).count();
            let art_ok = !has_art || guns_ready as f64 >= ART_READY * own_art.len() as f64;
            if own_inf.is_empty()
                || (ready as f64 >= ASSAULT_READY * own_inf.len() as f64 && art_ok)
                || contact * 10 >= own_inf.len()
                || w.tick >= ASSAULT_DEADLINE
            {
                self.assault = true;
            }
        }

        let mut orders: Vec<Order> = Vec::new();
        let mut decided = vec![false; w.units.len()];

        // ================= A. 贴敌步兵：集中攻击 =================
        let atk_of = |i: usize| {
            let u = &w.units[i];
            let pen = stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));
            tpl(u.kind).attack * ratio(u) * pen
        };
        let contact: Vec<usize> = own_inf.iter().copied().filter(|&i| dist_of(w.units[i].pos) == 1).collect();

        // 散开：清格推进后进攻者会挤进同一格（只剩一个方向、还吃堆叠惩罚）。
        // 每个贴敌堆叠格只留最强的一个连原地打，其余侧移到相邻空格，从新方向夹击同一目标。
        let mut taken = vec![false; n];
        let mut by_hex: HashMap<usize, Vec<usize>> = HashMap::new();
        for &i in &contact {
            by_hex.entry(g.cell(w.units[i].pos).unwrap()).or_default().push(i);
        }
        let mut stack_cells: Vec<usize> = by_hex.keys().copied().collect();
        stack_cells.sort_unstable();
        let mut spread: Vec<usize> = Vec::new();
        {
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
                        let sc = shared * 10 - (foe_adj(nb) - shared).max(0) * 4;
                        if best.is_none_or(|b| sc > b.0) {
                            best = Some((sc, nb));
                        }
                    }
                    if let Some((_, nb)) = best {
                        taken[g.cell(nb).unwrap()] = true;
                        spread.push(i);
                        decided[i] = true;
                        let u = &w.units[i];
                        if u.path.first() != Some(&nb) || u.path.len() != 1 {
                            orders.push(Order { unit: u.id.clone(), path: Some(vec![nb]), ..Default::default() });
                        }
                        self.last_dest.remove(&u.id);
                    }
                }
            }
        }
        let mut pending: Vec<usize> = contact.iter().copied().filter(|i| !spread.contains(i)).collect();
        let mut focus: HashMap<Axial, f64> = HashMap::new(); // 己方本回合围攻的敌格 → 预计伤害
        loop {
            // 每个候选敌格：相邻且尚未分配的贴敌步兵
            let mut by_target: HashMap<Axial, Vec<usize>> = HashMap::new();
            for &i in &pending {
                for b in w.units[i].pos.neighbors() {
                    if g.cell(b).is_some_and(|c| foe_cnt[c] > 0) {
                        by_target.entry(b).or_default().push(i);
                    }
                }
            }
            let mut best: Option<(f64, Axial, Vec<usize>, f64)> = None;
            let mut keys: Vec<Axial> = by_target.keys().copied().collect();
            keys.sort_by_key(|a| (a.q, a.r));
            for t in keys {
                let atts = &by_target[&t];
                let defs = &foe_units[&g.cell(t).unwrap()];
                let mut dirs: Vec<Axial> = atts.iter().map(|&i| w.units[i].pos).collect();
                dirs.sort_by_key(|a| (a.q, a.r));
                dirs.dedup();
                let flank = 1.0 + 0.2 * (dirs.len() as f64 - 1.0);
                let power: f64 = atts.iter().map(|&i| atk_of(i) * flank).sum();
                let att_def: f64 = atts.iter().map(|&i| tpl(w.units[i].kind).defense * ratio(&w.units[i])).sum();
                let lead = *defs.iter().max_by(|&&a, &&b| w.units[a].strength.total_cmp(&w.units[b].strength)).unwrap();
                let eff_def = tpl(w.units[lead].kind).defense * ratio(&w.units[lead]);
                let def_pen = stack_attack_efficiency(defs.len() as i32);
                let def_fire: f64 = defs.iter().map(|&d| tpl(w.units[d].kind).attack * ratio(&w.units[d]) * def_pen).sum();
                let dmg = casualties(power, eff_def);
                let back = casualties(def_fire, att_def);
                let kill = if dmg >= w.units[lead].strength { 30.0 } else { 0.0 };
                let art = if w.units[lead].kind == UnitKind::Artillery { 1.5 } else { 1.0 };
                let score = dmg * art - 0.6 * back + kill;
                if best.as_ref().is_none_or(|b| score > b.0) {
                    best = Some((score, t, atts.clone(), dmg));
                }
            }
            let Some((score, t, atts, dmg)) = best else { break };
            if score <= 0.0 {
                break;
            }
            focus.insert(t, dmg);
            for &i in &atts {
                decided[i] = true;
                let u = &w.units[i];
                if u.path.first() != Some(&t) || u.path.len() != 1 {
                    orders.push(Order { unit: u.id.clone(), path: Some(vec![t]), ..Default::default() });
                }
                self.last_dest.remove(&u.id);
            }
            pending.retain(|i| !atts.contains(i));
        }
        // 贴敌但交换比不利：原地固守，等友军凑方向
        for &i in &pending {
            decided[i] = true;
            hold(&mut orders, &w.units[i]);
            self.last_dest.remove(&w.units[i].id);
        }

        // ================= B. 未贴敌步兵 =================
        let mut free_inf: Vec<usize> = own_inf.iter().copied().filter(|&i| !decided[i]).collect();
        free_inf.sort_by_key(|&i| (dist_of(w.units[i].pos), i));

        let mut dirs_on: HashMap<Axial, i32> = HashMap::new(); // 敌格 → 己方已占 / 将占的进攻方向数（合围进度）
        if !self.assault {
            // 列阵推进：冒头的等主力，到列阵距离就停
            let mut ds: Vec<i32> = free_inf.iter().map(|&i| dist_of(w.units[i].pos)).collect();
            ds.sort_unstable();
            let median = ds.get(ds.len() / 2).copied().unwrap_or(0);
            for &i in &free_inf {
                let u = &w.units[i];
                let d = dist_of(u.pos);
                let leashed = has_art && art_dist(u.pos) >= ART_LEASH;
                if d <= STAGE_DIST || d + 2 < median || leashed {
                    // 列阵时也不扎堆：堆叠格里的连挪到旁边不更靠近敌人的空格
                    let c = g.cell(u.pos).unwrap();
                    let mut moved = false;
                    if own_cnt[c] > 1 {
                        let mates: Vec<usize> = own_inf.iter().copied().filter(|&k| w.units[k].pos == u.pos).collect();
                        if mates.first() != Some(&i) {
                            for nb in neighbors_for(u.pos, me) {
                                let Some(nc) = g.cell(nb) else { continue };
                                if foe_cnt[nc] == 0 && own_cnt[nc] == 0 && !taken[nc] && edist[nc] >= d.min(STAGE_DIST) {
                                    taken[nc] = true;
                                    moved = true;
                                    if u.path.first() != Some(&nb) || u.path.len() != 1 {
                                        orders.push(Order { unit: u.id.clone(), path: Some(vec![nb]), ..Default::default() });
                                    }
                                    break;
                                }
                            }
                        }
                    }
                    if !moved {
                        hold(&mut orders, u);
                    }
                    self.last_dest.remove(&u.id);
                } else {
                    let goal = nearest_foe(&foe_hexes, u.pos);
                    self.go(w, &g, &own_cnt, &foe_cnt, i, goal, Some(STAGE_DIST), &mut orders);
                }
            }
        } else {
            // 合围：抢攻击位。敌格价值随己方已占方向增加
            let mut slot_claim: HashMap<Axial, i32> = HashMap::new();
            for &i in &contact {
                let p = w.units[i].pos;
                *slot_claim.entry(p).or_default() += 1;
                for b in p.neighbors() {
                    if g.cell(b).is_some_and(|c| foe_cnt[c] > 0) {
                        *dirs_on.entry(b).or_default() += 1;
                    }
                }
            }
            let foe_value = |e: Axial, dirs: i32| -> f64 {
                let c = g.cell(e).unwrap();
                let units = &foe_units[&c];
                let strength: f64 = units.iter().map(|&k| w.units[k].strength).sum();
                let art = units.iter().any(|&k| w.units[k].kind == UnitKind::Artillery);
                let support = foe_adj(e);
                // 己方炮兵够得着的敌格优先（炮兵帮着打开缺口）；够不着的扣分，避免步兵脱离炮火掩护
                let cover = if !has_art { 0.0 } else if art_dist(e) <= ARTILLERY.range { 25.0 } else { -20.0 };
                // 护炮：摸到己方炮阵附近的敌军最优先
                let guard = if has_art && art_dist(e) <= GUARD_RADIUS { GUARD_BONUS } else { 0.0 };
                40.0 + 18.0 * dirs as f64 - 9.0 * support as f64 - 0.12 * strength + if art { 30.0 } else { 0.0 } + cover + guard
            };
            // 候选攻击位：与敌格相邻的空格
            let mut slots: Vec<Axial> = Vec::new();
            for &e in &foe_hexes {
                for b in e.neighbors() {
                    if g.cell(b).is_some_and(|c| foe_cnt[c] == 0) {
                        slots.push(b);
                    }
                }
            }
            slots.sort_by_key(|a| (a.q, a.r));
            slots.dedup();

            for &i in &free_inf {
                let u = &w.units[i];
                let mut best: Option<(f64, Axial, Axial)> = None;
                for &s in &slots {
                    let d = hex_distance(u.pos, s);
                    let threat = has_art && art_dist(s) <= GUARD_RADIUS + 1;
                    if d > if threat { SLOT_RADIUS + 8 } else { SLOT_RADIUS } {
                        continue;
                    }
                    let mut tv = f64::MIN;
                    let mut tgt = s;
                    for e in s.neighbors() {
                        if g.cell(e).is_some_and(|c| foe_cnt[c] > 0) {
                            let v = foe_value(e, *dirs_on.get(&e).unwrap_or(&0));
                            if v > tv {
                                tv = v;
                                tgt = e;
                            }
                        }
                    }
                    let danger = (foe_adj(s) - 1).max(0) as f64 * 12.0;
                    let crowd = *slot_claim.get(&s).unwrap_or(&0) as f64 * 35.0;
                    let sc = tv - danger - crowd - 6.0 * d as f64;
                    if best.is_none_or(|b| sc > b.0) {
                        best = Some((sc, s, tgt));
                    }
                }
                match best {
                    Some((_, s, tgt)) => {
                        let fresh = slot_claim.get(&s).copied().unwrap_or(0) == 0;
                        *slot_claim.entry(s).or_default() += 1;
                        if fresh {
                            *dirs_on.entry(tgt).or_default() += 1;
                        }
                        self.go(w, &g, &own_cnt, &foe_cnt, i, s, None, &mut orders);
                    }
                    None => {
                        let goal = nearest_foe(&foe_hexes, u.pos);
                        self.go(w, &g, &own_cnt, &foe_cnt, i, goal, Some(1), &mut orders);
                    }
                }
            }
        }

        // ================= C. 炮兵 =================
        let mut remaining: HashMap<usize, f64> = HashMap::new(); // 敌连 → 本回合已分配炮火后的预计剩余兵力
        for &i in &own_art {
            let u = &w.units[i];
            let d = dist_of(u.pos);
            // 敌步兵逼近（3 格内）：向己方步兵方向后撤
            let retreat_d = ART_RETREAT;
            let foe_inf_near = foe_hexes.iter().any(|&e| hex_distance(e, u.pos) <= retreat_d && foe_units[&g.cell(e).unwrap()].iter().any(|&k| w.units[k].kind == UnitKind::Infantry));
            if foe_inf_near {
                let mut best: Option<(i32, Axial)> = None;
                for b in neighbors_for(u.pos, me) {
                    let Some(c) = g.cell(b) else { continue };
                    if foe_cnt[c] > 0 {
                        continue;
                    }
                    let sc = edist[c] * 10 - idist[c].min(50) * 4 - own_cnt[c] * 3;
                    if best.is_none_or(|x| sc > x.0) {
                        best = Some((sc, b));
                    }
                }
                if let Some((_, b)) = best {
                    if edist[g.cell(b).unwrap()] >= d {
                        if u.path.first() != Some(&b) {
                            orders.push(Order { unit: u.id.clone(), path: Some(vec![b]), ..Default::default() });
                        }
                        continue;
                    }
                }
            }
            // 射程内：按预期伤害挑目标（逐个敌连核算剩余兵力，算到能打死就换目标）
            let my_atk = tpl(u.kind).attack * f64::max(0.30, u.strength / ARTILLERY.max_strength) * stack_attack_efficiency(g.cell(u.pos).map(|c| own_cnt[c]).unwrap_or(1));
            let range = tpl(u.kind).range;
            let mut best: Option<(f64, Axial, f64)> = None;
            if d <= range {
                for &e in &foe_hexes {
                    let dd = hex_distance(u.pos, e);
                    if dd < 2 || dd > range {
                        continue;
                    }
                    let units = &foe_units[&g.cell(e).unwrap()];
                    let mut dmg = 0.0;
                    let mut art = false;
                    let mut kills = 0;
                    for &k in units {
                        let t = &w.units[k];
                        let rem = remaining.get(&k).copied().unwrap_or(t.strength);
                        if rem <= 0.0 {
                            continue;
                        }
                        let shot = casualties(my_atk, tpl(t.kind).defense * ratio(t));
                        dmg += shot.min(rem);
                        if shot >= rem {
                            kills += 1;
                        }
                        art |= t.kind == UnitKind::Artillery;
                    }
                    if dmg <= 0.0 {
                        continue;
                    }
                    let mut sc = dmg * if art { 2.0 } else { 1.0 } + kills as f64 * 6.0;
                    if focus.contains_key(&e) {
                        sc *= 1.4;
                    }
                    // 打开缺口：冲击时集中轰击己方正在合围的敌格；列阵时轰击离己方战线最近、马上要进攻的敌军
                    if let Some(&k) = dirs_on.get(&e) {
                        sc *= 1.0 + 0.3 * k.min(3) as f64;
                    } else if !self.assault && g.cell(e).is_some_and(|c| idist[c] <= STAGE_DIST + 1) {
                        sc *= 1.5;
                    }
                    if best.is_none_or(|b| sc > b.0) {
                        best = Some((sc, e, my_atk));
                    }
                }
            }
            if let Some((_, e, atk)) = best {
                for &k in &foe_units[&g.cell(e).unwrap()] {
                    let t = &w.units[k];
                    let rem = remaining.entry(k).or_insert(t.strength);
                    *rem -= casualties(atk, tpl(t.kind).defense * ratio(t));
                }
                if u.bombard_target != Some(e) {
                    orders.push(Order { unit: u.id.clone(), bombard: Some(e), ..Default::default() });
                }
                self.last_dest.remove(&u.id);
                continue;
            }
            // 己方步兵已打光：炮兵原地不动，等敌炮自己走进射程（先开火的一方占便宜）
            if own_inf.is_empty() {
                hold(&mut orders, u);
                continue;
            }
            // 没有目标且离步兵偏远：向步兵靠拢（有目标时持续开火优先，实测停火去跟步兵得不偿失）
            let i_d = g.cell(u.pos).map(|c| idist[c]).unwrap_or(i32::MAX);
            if i_d > INF_LEASH && i_d != i32::MAX {
                let goal = own_inf.iter().map(|&k| w.units[k].pos).min_by_key(|&p| (hex_distance(u.pos, p), p.q, p.r)).unwrap();
                self.go(w, &g, &own_cnt, &foe_cnt, i, goal, Some(2), &mut orders);
                continue;
            }
            // 以少打多时不开进敌炮射程（留给步兵去冲）
            let foe_art: Vec<Axial> = foe_hexes.iter().copied().filter(|&e| foe_units[&g.cell(e).unwrap()].iter().any(|&k| w.units[k].kind == UnitKind::Artillery)).collect();
            let foe_guns: usize = foe_art.iter().map(|&e| foe_units[&g.cell(e).unwrap()].len()).sum();
            let near_foe_art = foe_art.iter().map(|&e| hex_distance(e, u.pos)).min().unwrap_or(i32::MAX);
            if own_art.len() < foe_guns && near_foe_art <= ARTILLERY.range + 2 {
                hold(&mut orders, u);
                continue;
            }
            // 射程外：向前推进到与敌保持 ART_STANDOFF
            let standoff = ART_STANDOFF;
            if d > standoff {
                let goal = nearest_foe(&foe_hexes, u.pos);
                self.go(w, &g, &own_cnt, &foe_cnt, i, goal, Some(standoff), &mut orders);
            } else {
                hold(&mut orders, u);
            }
        }
        orders
    }

    /// 让第 `i` 个连前往 `goal`；`stop_at` 给出时，在离 goal 还剩这么多格时停（走不到敌占格上）。
    #[allow(clippy::too_many_arguments)]
    fn go(&mut self, w: &World, g: &Grid, own_cnt: &[i32], foe_cnt: &[i32], i: usize, goal: Axial, stop_at: Option<i32>, orders: &mut Vec<Order>) {
        let u = &w.units[i];
        if u.pos == goal {
            hold(orders, u);
            return;
        }
        // 目的地没变、路线还在走，每 4 回合才重新寻路一次
        if let Some(&(d, t)) = self.last_dest.get(&u.id) {
            let blocked = u.path.iter().take(2).any(|&a| g.cell(a).is_some_and(|c| foe_cnt[c] > 0));
            if d == goal && !u.path.is_empty() && !blocked && w.tick - t < 4 {
                return;
            }
        }
        let mut path = self.astar.find(g, own_cnt, foe_cnt, u.pos, goal);
        if let Some(k) = stop_at {
            let keep = path.len().saturating_sub(k as usize);
            path.truncate(keep);
        }
        // 不要走进敌占格（只有攻击时才这么做）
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
    let mut queue = std::collections::VecDeque::new();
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

fn hold(orders: &mut Vec<Order>, u: &Unit) {
    if !u.path.is_empty() || u.bombard_target.is_some() {
        orders.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
    }
}

fn nearest_foe(foe_hexes: &[Axial], from: Axial) -> Axial {
    *foe_hexes.iter().min_by_key(|&&e| (hex_distance(from, e), e.q, e.r)).unwrap()
}

/// 带“危险代价”的 A*：贴着敌格走代价高，己方拥挤处略高，敌占格不可通行（终点除外）。
#[derive(Default)]
struct AStar {
    g: Vec<i32>,
    from: Vec<i32>,
    stamp: Vec<u32>,
    epoch: u32,
}

impl AStar {
    fn find(&mut self, grid: &Grid, own_cnt: &[i32], foe_cnt: &[i32], start: Axial, goal: Axial) -> Vec<Axial> {
        let n = (grid.cols * grid.rows) as usize;
        if self.g.len() != n {
            self.g = vec![0; n];
            self.from = vec![-1; n];
            self.stamp = vec![0; n];
            self.epoch = 0;
        }
        self.epoch += 1;
        let (Some(sc), Some(gc)) = (grid.cell(start), grid.cell(goal)) else { return Vec::new() };
        let pos_of = |c: usize| offset_to_axial(c as i32 % grid.cols, c as i32 / grid.cols);
        let mut open = BinaryHeap::new();
        self.stamp[sc] = self.epoch;
        self.g[sc] = 0;
        self.from[sc] = -1;
        open.push(Reverse((hex_distance(start, goal) * 10, 0i32, sc)));
        let mut expanded = 0;
        let mut found = false;
        while let Some(Reverse((_, gcost, c))) = open.pop() {
            if c == gc {
                found = true;
                break;
            }
            if gcost > self.g[c] {
                continue;
            }
            expanded += 1;
            if expanded > 20_000 {
                break;
            }
            for b in pos_of(c).neighbors() {
                let Some(bc) = grid.cell(b) else { continue };
                if foe_cnt[bc] > 0 && bc != gc {
                    continue;
                }
                let danger = b.neighbors().iter().filter(|&&x| grid.cell(x).is_some_and(|xc| foe_cnt[xc] > 0)).count() as i32;
                let ng = gcost + 10 + danger * 4 + own_cnt[bc] * 2;
                if self.stamp[bc] != self.epoch || ng < self.g[bc] {
                    self.stamp[bc] = self.epoch;
                    self.g[bc] = ng;
                    self.from[bc] = c as i32;
                    open.push(Reverse((ng + hex_distance(b, goal) * 10, ng, bc)));
                }
            }
        }
        if !found {
            return Vec::new();
        }
        let mut path = Vec::new();
        let mut c = gc as i32;
        while c >= 0 && c as usize != sc {
            path.push(pos_of(c as usize));
            c = self.from[c as usize];
        }
        path.reverse();
        path
    }
}
