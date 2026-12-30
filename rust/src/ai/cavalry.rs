//! 骑兵队：给没有骑兵编制的 AI 用的公共模块（打法出自 ai-指挥链 的骑兵营，见 ai-指挥链/README.md）。
//!
//! 原 AI 照常给全军下令，骑兵队只替换骑兵连的命令，步兵、炮兵一概不动，所以各家流派不变：
//! - 截击：敌步骑摸到我方炮兵附近、或越过战线逼近大本营 → 最近的几个骑兵连赶去，从几个方向贴住再一起打；
//! - 袭击敌炮：附近有没人护的敌炮 → 绕开敌步骑的相邻格去打；
//! - 待命：没任务时停在炮群后面，不去填战线；炮打光了就把骑兵还给原 AI。
//!
//! 只用 `local` 里看得见的敌军。哪家用由实测决定，见 `USERS`。
use crate::engine::*;
use std::collections::{HashMap, HashSet};

/// 一队最多几个连
const SQUAD: usize = 4;
/// 一回合最多派几队（大规模对局用；100 档只有 4 个骑兵连，就是一队）
const MAX_SQUADS: usize = 8;
/// 截击：敌步骑离我活炮不超过几格 / 越过战线且离大本营不超过几格
const GUN_R: i32 = 8;
const HQ_R: i32 = 12;
/// 截击：几个方向贴住才一起打
const DIRS: usize = 3;
/// 截击：离目标不超过几格才去；目标 2 格内敌步骑多于几个不去
const ETA: i32 = 8;
const CROWD: i32 = 2;
/// 袭炮：离目标不超过几格；目标 10 格内别的敌炮不超过几门
const RAID_R: i32 = 14;
const RAID_GUNS: usize = 8;
/// 待命点在炮群后几列
const BACK: i32 = 2;
/// 组织度低于这个比例的连不派任务
const FIT: f64 = 0.5;

#[derive(Default)]
pub struct Corps {
    /// 上回合盯着的敌军，优先接着打，免得来回换目标
    targets: HashSet<String>,
    /// 上回合由骑兵队指挥的连
    led: HashSet<String>,
}

fn foot(k: UnitKind) -> bool {
    matches!(k, UnitKind::Infantry | UnitKind::Cavalry)
}

fn org(u: &Unit) -> f64 {
    u.morale / tpl(u.kind).max_morale.max(1.0)
}

struct Map {
    cols: i32,
    rows: i32,
    /// 每格敌军数、敌步骑数、敌步骑控制区
    foes: Vec<i32>,
    foot: Vec<i32>,
    zoc: Vec<bool>,
    terrain: std::sync::Arc<Terrain>,
}

/// 一步最多 6 + 控制区 6 + 上坡 10 点，桶要比它多
const BUCKETS: usize = 24;

impl Map {
    fn cell(&self, p: Axial) -> Option<usize> {
        let (c, r) = axial_to_offset(p);
        (c >= 0 && r >= 0 && c < self.cols && r < self.rows).then(|| (r * self.cols + c) as usize)
    }

    /// p 的 r 格内有几个敌步骑连
    fn foot_near(&self, p: Axial, r: i32) -> i32 {
        let mut n = 0;
        for dq in -r..=r {
            for dr in (-r).max(-dq - r)..=r.min(-dq + r) {
                n += self.cell(Axial { q: p.q + dq, r: p.r + dr }).map_or(0, |c| self.foot[c]);
            }
        }
        n
    }

    /// 从 from 到 goal 的最省路线（不含起点）；敌占格不走，敌控制区算两步，avoid 时控制区一律不进。走不到返回 None。
    fn route(&self, from: Axial, goal: Axial, avoid: bool) -> Option<Vec<Axial>> {
        let (start, end) = (self.cell(from)?, self.cell(goal)?);
        let mut dist = vec![i32::MAX; self.foes.len()];
        let mut prev: HashMap<usize, Axial> = HashMap::new();
        let mut buckets: [Vec<Axial>; BUCKETS] = std::array::from_fn(|_| Vec::new());
        dist[start] = 0;
        buckets[0].push(from);
        let (mut d, mut empty) = (0i32, 0);
        while empty < BUCKETS {
            let mut now = std::mem::take(&mut buckets[d as usize % BUCKETS]);
            empty = if now.is_empty() { empty + 1 } else { 0 };
            while let Some(p) = now.pop() {
                let c = self.cell(p).unwrap();
                if dist[c] != d {
                    continue;
                }
                if c == end {
                    let (mut path, mut cur) = (vec![], goal);
                    while cur != from {
                        path.push(cur);
                        cur = prev[&self.cell(cur).unwrap()];
                    }
                    path.reverse();
                    return Some(path);
                }
                for nb in p.neighbors() {
                    let Some(n) = self.cell(nb) else { continue };
                    if self.foes[n] > 0 || avoid && self.zoc[n] || self.terrain.cliff(p, nb) {
                        continue;
                    }
                    let nd = d + 6 + 6 * i32::from(self.zoc[n]) + self.terrain.climb(p, nb);
                    if nd < dist[n] {
                        dist[n] = nd;
                        prev.insert(n, p);
                        buckets[nd as usize % BUCKETS].push(nb);
                    }
                }
            }
            d += 1;
        }
        None
    }
}

impl Corps {
    /// 在原 AI 的命令上改：骑兵连换成骑兵队的命令，其余原样返回。
    pub fn take_over(&mut self, w: &World, me: Faction, mut orders: Vec<Order>) -> Vec<Order> {
        let mine = |u: &&Unit| u.faction == me && u.strength > 0.0;
        let mut free: Vec<&Unit> = w.units.iter().filter(mine).filter(|u| u.kind == UnitKind::Cavalry && !w.is_routing(&u.id)).collect();
        if free.is_empty() {
            return orders;
        }
        let hq = headquarters(w.cols, w.rows, me);
        let fwd = if axial_to_offset(hq).0 * 2 < w.cols { 1 } else { -1 };
        let depth = |p: Axial| axial_to_offset(p).0 * fwd;
        let guns: Vec<Axial> = w.units.iter().filter(mine).filter(|u| u.kind == UnitKind::Artillery).map(|u| u.pos).collect();
        // 战线：我方步兵纵深的中位数
        let mut depths: Vec<i32> = w.units.iter().filter(mine).filter(|u| u.kind == UnitKind::Infantry).map(|u| depth(u.pos)).collect();
        depths.sort_unstable();
        let line = depths.get(depths.len() / 2).copied().unwrap_or(depth(hq) + HQ_R);
        let foes: Vec<&Unit> = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0).collect();
        let n = (w.cols * w.rows) as usize;
        let mut m = Map { cols: w.cols, rows: w.rows, foes: vec![0; n], foot: vec![0; n], zoc: vec![false; n], terrain: w.terrain.clone() };
        for u in &foes {
            let Some(c) = m.cell(u.pos) else { continue };
            m.foes[c] += 1;
            if foot(u.kind) {
                m.foot[c] += 1;
                for nb in u.pos.neighbors() {
                    if let Some(k) = m.cell(nb) {
                        m.zoc[k] = true;
                    }
                }
            }
        }
        let foe_guns: Vec<Axial> = foes.iter().filter(|u| u.kind == UnitKind::Artillery).map(|u| u.pos).collect();

        let mut mine_now: HashMap<String, Order> = HashMap::new();
        let mut targets = HashSet::new();
        for _ in 0..MAX_SQUADS {
            let Some((t, raid)) = self.pick(&m, &free, &foes, &guns, &foe_guns, &targets, hq, line, &depth) else { break };
            targets.insert(t.id.clone());
            let mut squad: Vec<&Unit> = free.iter().copied().filter(|u| org(u) >= FIT).collect();
            squad.sort_by_key(|u| (hex_distance(u.pos, t.pos), u.id.clone()));
            squad.truncate(SQUAD);
            let mut claim: Vec<Axial> = Vec::new();
            for u in squad {
                if let Some(o) = Self::lead(w, &m, me, u, t, raid, &mut claim) {
                    mine_now.insert(u.id.clone(), o);
                    free.retain(|f| f.id != u.id);
                }
            }
        }
        self.targets = targets;
        if !guns.is_empty() {
            let (gc, gr) = guns.iter().map(|&p| axial_to_offset(p)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
            let k = guns.len() as i32;
            for (i, u) in free.iter().enumerate() {
                let post = offset_to_axial((gc / k - fwd * BACK).clamp(2, w.cols - 3), (gr / k + 4 * (i as i32 % 4) - 6).clamp(1, w.rows - 2));
                let path = m.route(u.pos, post, false).unwrap_or_default();
                mine_now.insert(u.id.clone(), march(u, path));
            }
        }
        // 刚交还的连：原 AI 没给新命令的话，别沿着旧任务的路线继续冲
        for u in &free {
            if self.led.contains(&u.id) && !mine_now.contains_key(&u.id) && !orders.iter().any(|o| o.unit == u.id) {
                orders.push(march(u, vec![]));
            }
        }
        orders.retain(|o| !mine_now.contains_key(&o.unit));
        self.led = mine_now.keys().cloned().collect();
        let mut led: Vec<Order> = mine_now.into_values().collect();
        led.sort_by(|a, b| a.unit.cmp(&b.unit));
        orders.extend(led);
        orders
    }

    /// 挑下一个目标：截击优先，其次袭炮。返回 (目标, 是不是袭炮)。
    #[allow(clippy::too_many_arguments)]
    fn pick<'a>(&self, m: &Map, free: &[&Unit], foes: &[&'a Unit], guns: &[Axial], foe_guns: &[Axial], taken: &HashSet<String>, hq: Axial, line: i32, depth: &dyn Fn(Axial) -> i32) -> Option<(&'a Unit, bool)> {
        let fit = |min: f64| free.iter().filter(|u| org(u) >= min).count();
        if fit(FIT) < 2 {
            return None;
        }
        let eta = |p: Axial| free.iter().filter(|u| org(u) >= FIT).map(|u| hex_distance(u.pos, p)).min().unwrap_or(99);
        let keep = |u: &Unit| self.targets.contains(&u.id);
        let open = || foes.iter().copied().filter(|u| !taken.contains(&u.id));
        let hit = open()
            .filter(|u| foot(u.kind) && depth(u.pos) <= line + 2)
            .filter_map(|u| {
                let slack = if keep(u) { 2 } else { 0 };
                if eta(u.pos) > ETA + slack {
                    return None;
                }
                let (dg, dh) = (guns.iter().map(|&g| hex_distance(g, u.pos)).min().unwrap_or(99), hex_distance(u.pos, hq));
                let near = dg <= GUN_R + slack || depth(u.pos) <= line && dh <= HQ_R + slack;
                (near && m.foot_near(u.pos, 2) <= CROWD).then(|| (dg.min(dh) - 2 * slack, &u.id, u))
            })
            .min_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
        if let Some((_, _, u)) = hit {
            return Some((u, false));
        }
        let going = open().any(|u| u.kind == UnitKind::Artillery && keep(u));
        if if going { fit(0.6) >= 2 } else { fit(0.8) >= 3 } {
            let hit = open()
                .filter(|u| u.kind == UnitKind::Artillery)
                .filter_map(|u| {
                    let e = eta(u.pos);
                    if e > RAID_R || m.foot_near(u.pos, 2) > 0 || m.foot_near(u.pos, 4) > 1 {
                        return None;
                    }
                    let others = foe_guns.iter().filter(|&&p| hex_distance(p, u.pos) <= 10).count();
                    (others <= RAID_GUNS + 1).then(|| (e + others as i32 - if keep(u) { 4 } else { 0 }, &u.id, u))
                })
                .min_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
            return hit.map(|(_, _, u)| (u, true));
        }
        None
    }

    /// 一个连对目标 t 的命令；没有位置或走不到返回 None（留给原 AI 指挥）。
    fn lead(w: &World, m: &Map, me: Faction, u: &Unit, t: &Unit, raid: bool, claim: &mut Vec<Axial>) -> Option<Order> {
        if hex_distance(u.pos, t.pos) == 1 {
            claim.push(u.pos);
            let dirs = t.pos.neighbors().into_iter().filter(|&p| w.units.iter().any(|x| x.faction == me && x.pos == p && x.strength > 0.0 && foot(x.kind))).count();
            let weak = t.strength < 50.0 || t.morale < 8.0;
            let go = raid || dirs >= DIRS || weak && dirs >= 2;
            return Some(march(u, if go { vec![t.pos] } else { vec![] }));
        }
        let dest = t
            .pos
            .neighbors()
            .into_iter()
            .filter(|p| !claim.contains(p) && m.cell(*p).is_some_and(|c| m.foes[c] == 0 && !(raid && m.zoc[c])))
            .min_by_key(|&p| (hex_distance(p, u.pos), p.q, p.r))?;
        let path = m.route(u.pos, dest, raid)?;
        claim.push(dest);
        Some(march(u, path))
    }
}

/// 沿 path 走；空路线就是原地固守。
fn march(u: &Unit, path: Vec<Axial>) -> Order {
    if path.is_empty() {
        Order { unit: u.id.clone(), hold: true, ..Default::default() }
    } else {
        Order { unit: u.id.clone(), path: Some(path), ..Default::default() }
    }
}

/// 用骑兵队的 AI。11 家都试过，只留换新种子后仍然涨分的（数据见 ai/README.md「骑兵队」）。
pub const USERS: [&str; 3] = [super::claude::ID, super::gpt::ID, super::hermes::ID];
