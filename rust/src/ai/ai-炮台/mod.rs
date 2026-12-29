//! 「炮台」流派（id: `ai-炮台`）：20 门炮编成一个炮团，步兵护在两翼和后面，整体机动。
//! 像古代带护卫的弓队：炮打得着敌人、自己又没被压着打，就停下来一直打，把对方耗死；
//! 敌人贴上来，护卫步兵上去把它挡住、吃掉，不让它摸到炮。只用 `plan()` 传进来的迷雾局面。
//!
//! 规则上的三点决定了「炮团」怎么摆（见 docs/combat-and-stacking.md、rules.md）：
//! - 同格叠得越多，每个连的攻击（含炮击）越低：叠 6 个以上只剩 20%，20 门叠一格只相当于 4 门；
//!   炮击打进一格，格里每个存活的连各吃一份伤害。所以默认每格 1 门（`GUNS_PER_CELL`），
//!   环境变量 `P571_PT_STACK=n` 可改成每格 n 门做对比。
//! - 视野 10 格、炮射程也是 10 格：谁先停稳展开，对轰谁占便宜。所以炮台「以逸待劳」——
//!   先在大本营前摆好、展开，等敌人走进射程；很久看不见敌人才整体往前挪一列。
//! - 敌炮一般在第一次看见我方单位时停下。炮排在最前面，步兵只在两翼和后面，
//!   敌炮停下的地方就正好在我炮射程里，而且它刚停、还没展开。

use crate::engine::*;
use std::collections::{HashMap, HashSet};

pub const ID: &str = "ai-炮台";
pub const NAME: &str = "ai-炮台（护卫炮团）";

/// 每格放几门炮（默认 1：火力不打折、挨一发炮只伤一门）。
const GUNS_PER_CELL: usize = 1;
/// 炮团正面宽几行（两排炮各这么多格）。
const GUN_ROWS: i32 = 10;
/// 开局炮团前排摆在大本营前几列（大本营仍在炮的射程里）。
const FRONT0: i32 = 8;
/// 留在大本营上的守军连数（攻占大本营即胜，不能空家）。
const GARRISON: usize = 4;
/// 敌步兵离任一门炮这么近，就算摸上来了，护卫要上去挡。
const INTRUDE_R: i32 = 4;
/// 每个摸上来的敌格派几个护卫连去挡。
const PER_INTRUDER: usize = 3;
/// 敌情记忆多少回合。
const MEMORY: i32 = 40;
/// 大本营多少格内出现敌人算家里告急。
const HOME_ALARM: i32 = 8;
/// 多少回合看不见任何敌人，炮台才往前挪。
const QUIET: i32 = 24;
/// 开局这么多回合还没见过敌人，就开始往前挪。
const NO_CONTACT: i32 = 200;
/// 往前挪一列至少隔几回合。
const STEP_EVERY: i32 = 6;
/// 至少多少比例的炮已经站在自己炮位上，炮台才继续往前挪（不让炮团跑散）。
const FORMED: f64 = 0.9;
/// 骚扰队：炮台至少留这么多护卫，多出来的步兵编成骚扰队去逼敌炮挪窝。
const ESCORT_MIN: usize = 16;
/// 骚扰队最多多少连（每队 RAID_GROUP 连）。
const RAID_MAX: usize = 48;
const RAID_GROUP: usize = 3;
/// 骚扰队离敌炮保持的距离（逼它后退挪窝；炮旁没步兵护着就直接冲上去）。
const RAID_DIST: i32 = 2;
/// 敌炮周围 3 格内的敌步兵不超过这么多，就算没人护着，直接冲。
const RAID_UNGUARDED: usize = 1;
/// 撤退跑出去几格、撤多少回合。
const RAID_FLEE: i32 = 6;
const RAID_FLEE_TICKS: i32 = 8;
/// 骚扰队连的兵力低于这个就退回炮台当护卫。
const RAID_MIN_STR: f64 = 45.0;

#[derive(Clone, Copy)]
struct Seen {
    pos: Axial,
    kind: UnitKind,
    tick: i32,
    /// 最后一次看见时的兵力（残局估算对面还剩多少用）
    power: f64,
}

#[derive(Default)]
pub struct Ai {
    /// 炮团前排所在列、正面中心行
    front: Option<(i32, i32)>,
    last_step: i32,
    last_seen_any: i32,
    seen: HashMap<String, Seen>,
    garrison: Vec<String>,
    /// 骚扰队成员（按顺序每 RAID_GROUP 个一队）
    raiders: Vec<String>,
    /// 正在撤退的骚扰连：撤到哪、撤到第几回合
    flee: HashMap<String, (Axial, i32)>,
}

fn in_map(w: &World, col: i32, row: i32) -> bool {
    col >= 0 && row >= 0 && col < w.cols && row < w.rows
}

/// 能近战、能直射的「脚」：普通步兵 + 骑兵（骑兵就是快步兵，不是炮兵）。
fn is_foot(kind: UnitKind) -> bool {
    matches!(kind, UnitKind::Infantry | UnitKind::Cavalry)
}

/// 这个连这回合能不能发起近战（组织度低于上限 30% 的连发不起来，派上去只是送）。
fn can_melee(u: &Unit) -> bool {
    u.morale >= ORG_ATTACK_MIN_FRAC * org_max(u.kind)
}

/// 估算交换比用的「攻击力」：兵力 × 补给系数（补给低于一半攻击打折）。
fn power(u: &Unit) -> f64 {
    u.strength * supply_factor(u.supply, tpl(u.kind).max_supply)
}

impl Ai {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn plan(&mut self, w: &World, me: Faction) -> Vec<Order> {
        let tick = w.tick;
        let stack = std::env::var("P571_PT_STACK").ok().and_then(|s| s.parse::<usize>().ok()).unwrap_or(GUNS_PER_CELL).max(1);
        let my_hq = headquarters(w.cols, w.rows, me);
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let (hq_col, hq_row) = axial_to_offset(my_hq);
        let (foe_col, _) = axial_to_offset(foe_hq);
        let fwd = if foe_col >= hq_col { 1 } else { -1 };

        // 自己的兵：溃退中的连由引擎接管（不听指挥），运输队引擎也接管——都不列进来、不算兵力、不编组。
        let mine = |i: usize| {
            w.units[i].faction == me
                && w.units[i].strength > 0.0
                && is_combat(w.units[i].kind)
                && !w.is_routing(&w.units[i].id)
        };
        let mut guns: Vec<usize> = (0..w.units.len()).filter(|&i| mine(i) && w.units[i].kind == UnitKind::Artillery).collect();
        // 步兵位：普通步兵 + 骑兵（骑兵当快步兵用，能近战、能直射，不能炮击）
        let mut inf: Vec<usize> = (0..w.units.len()).filter(|&i| mine(i) && is_foot(w.units[i].kind)).collect();
        guns.sort_by(|&a, &b| w.units[a].id.cmp(&w.units[b].id));
        inf.sort_by(|&a, &b| w.units[a].id.cmp(&w.units[b].id));
        // 敌军：运输队不是威胁（不算战斗单位），溃退中的连也不是威胁（不听指挥、不开火），都不进威胁表。
        let foes: Vec<usize> = (0..w.units.len())
            .filter(|&i| w.units[i].faction != me && w.units[i].strength > 0.0 && is_combat(w.units[i].kind) && !w.is_routing(&w.units[i].id))
            .collect();
        // 但溃退的连、运输队照样占着格子：走路时避让它们，别把队友带进敌人的近战里。
        let foe_all: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction != me && w.units[i].strength > 0.0).collect();

        // ---- 敌情记忆
        for &i in &foes {
            self.seen.insert(w.units[i].id.clone(), Seen { pos: w.units[i].pos, kind: w.units[i].kind, tick, power: w.units[i].strength });
        }
        if !foes.is_empty() {
            self.last_seen_any = tick;
        }
        self.seen.retain(|_, s| tick - s.tick <= MEMORY);

        // ---- 守军：开局挑离大本营最近的几个连，整局固定
        if self.garrison.is_empty() {
            let mut by_d: Vec<usize> = inf.clone();
            by_d.sort_by_key(|&i| (hex_distance(w.units[i].pos, my_hq), w.units[i].id.clone()));
            self.garrison = by_d.iter().take(GARRISON).map(|&i| w.units[i].id.clone()).collect();
        }
        let garrison: HashSet<String> = self.garrison.iter().cloned().collect();

        // ---- 炮台位置：开局摆在大本营前 FRONT0 列；很久看不见敌人才往前挪一列
        let (mut fc, fr) = self.front.unwrap_or(((hq_col + fwd * FRONT0).clamp(2, w.cols - 3), hq_row));
        let gun_cells = |fc: i32| -> Vec<Axial> {
            // 两排：前排 fc、后排 fc-fwd，从中间往两边排
            let mut rows: Vec<i32> = (fr - GUN_ROWS / 2..fr - GUN_ROWS / 2 + GUN_ROWS).collect();
            rows.sort_by_key(|&r| ((r - fr).abs(), r));
            let mut v = Vec::new();
            for rank in 0..2 {
                for &r in &rows {
                    let c = fc - fwd * rank;
                    if in_map(w, c, r) {
                        v.push(offset_to_axial(c, r));
                    }
                }
            }
            v
        };
        let n_cells = guns.len().div_ceil(stack).max(1);
        let cells_now: Vec<Axial> = gun_cells(fc).into_iter().take(n_cells).collect();
        let formed = if guns.is_empty() {
            1.0
        } else {
            guns.iter().filter(|&&g| cells_now.contains(&w.units[g].pos)).count() as f64 / guns.len() as f64
        };
        // 接敌前原地等（以逸待劳）；接过敌、敌人又消失 QUIET 回合才往前挪；开局 NO_CONTACT 回合还没见过敌人也挪
        let contacted = self.last_seen_any > 0 || tick >= NO_CONTACT;
        if contacted && tick - self.last_seen_any >= QUIET && tick - self.last_step >= STEP_EVERY && formed >= FORMED && (foe_col - fc) * fwd > 3 {
            fc += fwd;
            self.last_step = tick;
        }
        self.front = Some((fc, fr));
        let gun_cells: Vec<Axial> = gun_cells(fc).into_iter().take(n_cells).collect();

        if std::env::var("P571_PT_DBG").is_ok() && tick % 8 == 0 && tick <= 200 {
            let fire = guns.iter().filter(|&&g| w.units[g].bombard_target.is_some()).count();
            let mv = guns.iter().filter(|&&g| !w.units[g].path.is_empty()).count();
            let dep = guns.iter().filter(|&&g| w.units[g].deployed()).count();
            let fg = foes.iter().filter(|&&e| w.units[e].kind == UnitKind::Artillery).count();
            let dmin = guns.iter().flat_map(|&g| foes.iter().map(move |&e| hex_distance(w.units[g].pos, w.units[e].pos))).min().unwrap_or(-1);
            eprintln!("PT t{} fc {} guns {} formed {:.2} fire {} move {} dep {} foes {} fguns {} dmin {} last_seen {}", tick, fc, guns.len(), formed, fire, mv, dep, foes.len(), fg, dmin, self.last_seen_any);
        }
        let mut orders: Vec<Order> = Vec::new();
        let push_move = |orders: &mut Vec<Order>, u: &Unit, to: Axial| {
            if u.pos == to {
                if !u.path.is_empty() || u.bombard_target.is_some() {
                    orders.push(Order { unit: u.id.clone(), hold: true, ..Default::default() });
                }
            } else if u.path.last() != Some(&to) {
                orders.push(Order { unit: u.id.clone(), move_to: Some(to), ..Default::default() });
            }
        };

        // ---- 炮：分炮位（贪心，近的先配）
        let mut cap: HashMap<Axial, usize> = gun_cells.iter().map(|&c| (c, stack)).collect();
        let mut pairs: Vec<(i32, usize, Axial)> = Vec::new();
        for &g in &guns {
            for &c in &gun_cells {
                pairs.push((hex_distance(w.units[g].pos, c), g, c));
            }
        }
        pairs.sort_by_key(|&(d, g, c)| (d, w.units[g].id.clone(), c.q, c.r));
        let mut gun_slot: HashMap<usize, Axial> = HashMap::new();
        for (_, g, c) in pairs {
            if gun_slot.contains_key(&g) {
                continue;
            }
            let k = cap.get_mut(&c).unwrap();
            if *k == 0 {
                continue;
            }
            *k -= 1;
            gun_slot.insert(g, c);
        }

        // 摸上来的敌步兵：离任一门炮 INTRUDE_R 格内
        let mut intruders: Vec<usize> = foes
            .iter()
            .copied()
            .filter(|&e| is_foot(w.units[e].kind) && guns.iter().any(|&g| hex_distance(w.units[g].pos, w.units[e].pos) <= INTRUDE_R))
            .collect();
        intruders.sort_by_key(|&e| (guns.iter().map(|&g| hex_distance(w.units[g].pos, w.units[e].pos)).min().unwrap_or(99), w.units[e].id.clone()));

        // 炮击：按目标价值集火。敌炮最优先，其次摸上来的敌步兵，再次其余。每个目标格有派炮上限。
        let mut fire_on: Vec<(Axial, f64, usize)> = Vec::new();
        {
            let mut m: HashMap<Axial, (f64, usize)> = HashMap::new();
            for &e in &foes {
                let u = &w.units[e];
                let (v, lim) = match u.kind {
                    UnitKind::Artillery => (30.0 + (20.0 - u.strength), 5),
                    UnitKind::Infantry | UnitKind::Cavalry | UnitKind::Transport => (if intruders.contains(&e) { 20.0 } else { 10.0 } + (100.0 - u.strength) * 0.05, 6),
                };
                let ent = m.entry(u.pos).or_insert((0.0, 0));
                ent.0 += v;
                ent.1 = ent.1.max(lim);
            }
            fire_on.extend(m.into_iter().map(|(c, (v, l))| (c, v, l)));
            fire_on.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap().then((a.0.q, a.0.r).cmp(&(b.0.q, b.0.r))));
        }
        let mut fire_cnt: HashMap<Axial, usize> = HashMap::new();
        for &g in &guns {
            let u = &w.units[g];
            let slot = gun_slot.get(&g).copied().unwrap_or(u.pos);
            // 被贴脸：往后退一格（护卫会上来）
            let adj_inf = foes.iter().any(|&e| is_foot(w.units[e].kind) && hex_distance(w.units[e].pos, u.pos) <= 1);
            if adj_inf {
                let back = u
                    .pos
                    .neighbors()
                    .into_iter()
                    .filter(|&n| {
                        let (c, r) = axial_to_offset(n);
                        in_map(w, c, r) && !foe_all.iter().any(|&e| w.units[e].pos == n)
                    })
                    .max_by_key(|&n| {
                        let d = foes.iter().filter(|&&e| is_foot(w.units[e].kind)).map(|&e| hex_distance(w.units[e].pos, n)).min().unwrap_or(99);
                        (d, -axial_to_offset(n).0 * fwd, -n.q, -n.r)
                    });
                if let Some(b) = back {
                    orders.push(Order { unit: u.id.clone(), path: Some(vec![b]), ..Default::default() });
                    continue;
                }
            }
            let best = fire_on.iter().find(|&&(cell, _, lim)| {
                let d = hex_distance(u.pos, cell);
                d >= 2 && d <= ARTILLERY.range && fire_cnt.get(&cell).copied().unwrap_or(0) < lim
            });
            // 在炮位上（或离炮位一格内）有目标就打；否则去炮位
            match best {
                Some(&(cell, _, _)) if hex_distance(u.pos, slot) <= 1 => {
                    *fire_cnt.entry(cell).or_default() += 1;
                    if u.bombard_target != Some(cell) {
                        orders.push(Order { unit: u.id.clone(), bombard: Some(cell), ..Default::default() });
                    }
                }
                _ => push_move(&mut orders, u, slot),
            }
        }

        // ---- 步兵
        let alive_ids: HashSet<&str> = inf.iter().map(|&i| w.units[i].id.as_str()).collect();
        self.raiders.retain(|id| alive_ids.contains(id.as_str()));
        let raider_set: HashSet<String> = self.raiders.iter().cloned().collect();
        let mut free_inf: Vec<usize> = inf.iter().copied().filter(|&i| !garrison.contains(&w.units[i].id) && !raider_set.contains(&w.units[i].id)).collect();
        // 1) 守军守大本营
        for &i in &inf {
            if !garrison.contains(&w.units[i].id) {
                continue;
            }
            let u = &w.units[i];
            let tgt = foes.iter().copied().filter(|&e| can_melee(u) && hex_distance(w.units[e].pos, u.pos) == 1 && power(&w.units[e]) < power(u) * 0.7).min_by_key(|&e| (w.units[e].strength as i32, w.units[e].id.clone()));
            if let Some(e) = tgt {
                let t = w.units[e].pos;
                if !(u.path.len() == 1 && u.path[0] == t) {
                    orders.push(Order { unit: u.id.clone(), path: Some(vec![t]), ..Default::default() });
                }
            } else {
                push_move(&mut orders, u, my_hq);
            }
        }
        // 派人去打某个敌格：从空闲护卫里挑离它最近的 n 个
        let send = |free: &mut Vec<usize>, orders: &mut Vec<Order>, target: Axial, n: usize| {
            free.sort_by_key(|&i| (hex_distance(w.units[i].pos, target), w.units[i].id.clone()));
            let take: Vec<usize> = free.iter().copied().filter(|&i| can_melee(&w.units[i])).take(n).collect();
            for i in take {
                free.retain(|&x| x != i);
                let u = &w.units[i];
                if hex_distance(u.pos, target) == 1 {
                    if !(u.path.len() == 1 && u.path[0] == target) {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![target]), ..Default::default() });
                    }
                } else if u.path.last() != Some(&target) {
                    orders.push(Order { unit: u.id.clone(), move_to: Some(target), ..Default::default() });
                }
            }
        };
        // 2) 家里告急：派人回去
        let mut home_threats: Vec<usize> = foes.iter().copied().filter(|&e| hex_distance(w.units[e].pos, my_hq) <= HOME_ALARM).collect();
        home_threats.sort_by_key(|&e| (hex_distance(w.units[e].pos, my_hq), w.units[e].id.clone()));
        let mut done_cells: HashSet<Axial> = HashSet::new();
        for e in home_threats.into_iter().take(4) {
            let p = w.units[e].pos;
            if done_cells.insert(p) {
                send(&mut free_inf, &mut orders, p, 2);
            }
        }
        // 3) 摸上来的敌步兵：护卫上去挡
        for &e in &intruders {
            let p = w.units[e].pos;
            if done_cells.insert(p) {
                send(&mut free_inf, &mut orders, p, PER_INTRUDER);
            }
        }
        // 4) 护卫附近 3 格内的敌炮：顺手端掉（炮只有 20 兵力）
        for &e in foes.iter().filter(|&&e| w.units[e].kind == UnitKind::Artillery) {
            let p = w.units[e].pos;
            if !done_cells.contains(&p) && free_inf.iter().any(|&i| hex_distance(w.units[i].pos, p) <= 3) {
                done_cells.insert(p);
                send(&mut free_inf, &mut orders, p, 2);
            }
        }
        // 4.5) 骚扰队：多出来的步兵专门去逼敌炮挪窝；有被围的风险就撤开乱窜
        let known_guns: Vec<Axial> = {
            let mut v: Vec<Axial> = self.seen.values().filter(|s| s.kind == UnitKind::Artillery).map(|s| s.pos).collect();
            v.sort_by_key(|a| (a.q, a.r));
            v.dedup();
            v
        };
        if !known_guns.is_empty() {
            // 补员：护卫多于 ESCORT_MIN 时，把满编的空闲护卫编进骚扰队（离敌炮近的先编）
            let knob: Vec<usize> = std::env::var("P571_PT_RAID").ok().map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default();
            let (raid_max, escort_min) = (knob.first().copied().unwrap_or(RAID_MAX), knob.get(1).copied().unwrap_or(ESCORT_MIN));
            while self.raiders.len() < raid_max && free_inf.len() > escort_min {
                let pick = free_inf
                    .iter()
                    .copied()
                    .filter(|&i| w.units[i].strength >= 80.0)
                    .min_by_key(|&i| (known_guns.iter().map(|&g| hex_distance(g, w.units[i].pos)).min().unwrap_or(99), w.units[i].id.clone()));
                let Some(i) = pick else { break };
                free_inf.retain(|&x| x != i);
                self.raiders.push(w.units[i].id.clone());
            }
        }
        // 残了的骚扰连退回护卫
        let weak: Vec<String> = self.raiders.iter().filter(|id| inf.iter().any(|&i| w.units[i].id == **id && w.units[i].strength < RAID_MIN_STR)).cloned().collect();
        for id in &weak {
            self.raiders.retain(|x| x != id);
            if let Some(&i) = inf.iter().find(|&&i| w.units[i].id == *id) {
                free_inf.push(i);
            }
        }
        let center_pt = offset_to_axial(fc, fr);
        let foe_inf: Vec<Axial> = foes.iter().filter(|&&e| is_foot(w.units[e].kind)).map(|&e| w.units[e].pos).collect();
        let foe_at: HashSet<Axial> = foe_all.iter().map(|&e| w.units[e].pos).collect();
        self.flee.retain(|_, (_, until)| *until > tick);
        let groups: Vec<Vec<String>> = self.raiders.chunks(RAID_GROUP).map(|c| c.to_vec()).collect();
        for grp in groups {
            let members: Vec<usize> = grp.iter().filter_map(|id| inf.iter().copied().find(|&i| w.units[i].id == *id)).collect();
            if members.is_empty() {
                continue;
            }
            let gc = {
                let (sq, sr) = members.iter().fold((0, 0), |(a, b), &i| (a + w.units[i].pos.q, b + w.units[i].pos.r));
                Axial { q: sq / members.len() as i32, r: sr / members.len() as i32 }
            };
            // 目标：离本队最近的已知敌炮，没人护着的优先
            let target = known_guns.iter().copied().min_by_key(|&g| {
                let guards = foe_inf.iter().filter(|&&p| hex_distance(p, g) <= 3).count();
                (hex_distance(g, gc) + if guards <= RAID_UNGUARDED { 0 } else { 6 }, g.q, g.r)
            });
            for &i in &members {
                let u = &w.units[i];
                // 被围风险：两个以上方向贴着敌步兵，或 2 格内敌步兵 ≥3
                let adj_dirs = u.pos.neighbors().iter().filter(|n| foe_inf.contains(n)).count();
                let near2 = foe_inf.iter().filter(|&&p| hex_distance(p, u.pos) <= 2).count();
                if adj_dirs >= 2 || near2 >= 3 {
                    // 往远离敌步兵、偏向炮台的方向跑 RAID_FLEE 格
                    let mut best: Option<(i32, Axial)> = None;
                    for dq in -RAID_FLEE..=RAID_FLEE {
                        for dr in -RAID_FLEE..=RAID_FLEE {
                            let c = Axial { q: u.pos.q + dq, r: u.pos.r + dr };
                            let d = hex_distance(c, u.pos);
                            let (cc, rr) = axial_to_offset(c);
                            if d < RAID_FLEE - 1 || d > RAID_FLEE || !in_map(w, cc, rr) || foe_at.contains(&c) {
                                continue;
                            }
                            let safe = foe_inf.iter().map(|&p| hex_distance(p, c)).min().unwrap_or(20).min(20);
                            let sc = safe * 10 - hex_distance(c, center_pt);
                            if best.is_none_or(|(b, _)| sc > b) {
                                best = Some((sc, c));
                            }
                        }
                    }
                    if let Some((_, c)) = best {
                        self.flee.insert(u.id.clone(), (c, tick + RAID_FLEE_TICKS));
                    }
                }
                if let Some(&(dest, _)) = self.flee.get(&u.id) {
                    push_move(&mut orders, u, dest);
                    continue;
                }
                // 贴着敌炮：直接打；贴着明显弱的敌步兵：打
                let adj_gun = u.pos.neighbors().into_iter().find(|n| foes.iter().any(|&e| w.units[e].pos == *n && w.units[e].kind == UnitKind::Artillery));
                let adj_weak = foes.iter().copied().filter(|&e| hex_distance(w.units[e].pos, u.pos) == 1 && power(&w.units[e]) < power(u) * 0.6).map(|e| w.units[e].pos).next();
                if let Some(t) = adj_gun.or(adj_weak).filter(|_| can_melee(u)) {
                    if !(u.path.len() == 1 && u.path[0] == t) {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![t]), ..Default::default() });
                    }
                    continue;
                }
                let Some(tg) = target else {
                    free_inf.push(i);
                    continue;
                };
                let guards = foe_inf.iter().filter(|&&p| hex_distance(p, tg) <= 3).count();
                let dest = if guards <= RAID_UNGUARDED && foes.iter().any(|&e| w.units[e].pos == tg) {
                    tg
                } else {
                    // 敌炮 RAID_DIST 格外、离自己最近、没敌人的格
                    let mut best: Option<(i32, Axial)> = None;
                    for dq in -RAID_DIST..=RAID_DIST {
                        for dr in -RAID_DIST..=RAID_DIST {
                            let c = Axial { q: tg.q + dq, r: tg.r + dr };
                            let (cc, rr) = axial_to_offset(c);
                            if hex_distance(c, tg) != RAID_DIST || !in_map(w, cc, rr) || foe_at.contains(&c) {
                                continue;
                            }
                            let sc = -hex_distance(c, u.pos) - 3 * foe_inf.iter().filter(|&&p| hex_distance(p, c) <= 1).count() as i32;
                            if best.is_none_or(|(b, _)| sc > b) {
                                best = Some((sc, c));
                            }
                        }
                    }
                    best.map(|(_, c)| c).unwrap_or(tg)
                };
                if hex_distance(u.pos, dest) == 1 && foe_at.contains(&dest) && foes.iter().any(|&e| w.units[e].pos == dest) {
                    if !(u.path.len() == 1 && u.path[0] == dest) {
                        orders.push(Order { unit: u.id.clone(), path: Some(vec![dest]), ..Default::default() });
                    }
                } else {
                    push_move(&mut orders, u, dest);
                }
            }
        }
        // 5) 贴着护卫、又明显比它弱的敌连：吃掉
        let mut rest: Vec<usize> = Vec::new();
        for &i in &free_inf {
            let u = &w.units[i];
            let tgt = foes.iter().copied().filter(|&e| can_melee(u) && hex_distance(w.units[e].pos, u.pos) == 1 && power(&w.units[e]) < power(u) * 0.6).min_by_key(|&e| (w.units[e].strength as i32, w.units[e].id.clone()));
            if let Some(e) = tgt {
                let t = w.units[e].pos;
                if !(u.path.len() == 1 && u.path[0] == t) {
                    orders.push(Order { unit: u.id.clone(), path: Some(vec![t]), ..Default::default() });
                }
            } else {
                rest.push(i);
            }
        }
        // 6) 收尾：单局上限 7 天（2688 回合），打满算平局。所以「离打满不远、又明显占优」的时候不能再守着不动：
        //    看得见的敌兵明显少于我们（或者对面干脆藏着不露面），就把护卫全压向敌方大本营，
        //    打进去连守 96 回合（6 小时）即胜；沿路顺手把残敌搜掉。
        //    炮台推到敌方大本营附近也走这一支。
        let deadline_push = {
            let my_p: f64 = inf.iter().map(|&i| power(&w.units[i])).sum::<f64>();
            let foe_p: f64 = self.seen.values().map(|s| s.power).sum::<f64>();
            tick >= MATCH_MAX_TICKS - 400 && inf.len() >= 30 && foe_p < 0.7 * my_p
        };
        if deadline_push || hex_distance(offset_to_axial(fc, fr), foe_hq) <= 12 {
            for &i in &rest {
                push_move(&mut orders, &w.units[i], foe_hq);
            }
            return orders;
        }
        // 7) 其余护卫：两翼先站满，再一排排站在炮后面
        let half = GUN_ROWS / 2;
        let (lo, hi) = (fr - half, fr - half + GUN_ROWS - 1);
        let mut esc: Vec<(i32, i32)> = Vec::new();
        for k in 1..=3 {
            for rank in 0..2 {
                esc.push((fc - fwd * rank, lo - k));
                esc.push((fc - fwd * rank, hi + k));
            }
        }
        for back in 2..12 {
            let mut rr: Vec<i32> = (lo - 2..=hi + 2).collect();
            rr.sort_by_key(|&r| ((r - fr).abs(), r));
            for r in rr {
                esc.push((fc - fwd * back, r));
            }
        }
        let used: HashSet<Axial> = gun_cells.iter().copied().collect();
        let esc_cells: Vec<Axial> = esc
            .into_iter()
            .filter(|&(c, r)| in_map(w, c, r))
            .map(|(c, r)| offset_to_axial(c, r))
            .filter(|a| !used.contains(a))
            .take(rest.len())
            .collect();
        let mut pairs: Vec<(i32, usize, usize)> = Vec::new();
        for &i in &rest {
            for (ci, &c) in esc_cells.iter().enumerate() {
                pairs.push((hex_distance(w.units[i].pos, c), i, ci));
            }
        }
        pairs.sort_by_key(|&(d, i, ci)| (d, w.units[i].id.clone(), ci));
        let mut taken = vec![false; esc_cells.len()];
        let mut placed: HashSet<usize> = HashSet::new();
        for (_, i, ci) in pairs {
            if placed.contains(&i) || taken[ci] {
                continue;
            }
            taken[ci] = true;
            placed.insert(i);
            push_move(&mut orders, &w.units[i], esc_cells[ci]);
        }
        orders
    }
}
