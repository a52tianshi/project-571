//! ai-解围：给「围歼对解围」战役的蓝方用（孟良崮的国军）。
//! 被围部队一开战就往里收，贴着师部到补给点一线站成又小又厚的环形阵地（一格四个连），早到早挖工事，多出来的当预备队堵口子、反击；
//! 援军按批次抱团往包围圈打，附近兵力压得过才上，压不过就停下等后面的跟上。
//! 只看自己在迷雾下看得见的东西；分不清批次以外的任何内情。

use crate::campaign::{Campaign, Goal};
use crate::engine::*;
use std::collections::{HashMap, HashSet};

pub const ID: &str = "ai-解围";
pub const NAME: &str = "收缩固守·援军打进去";

/// 环形阵地离师部、补给点（以及两点连线）几格，每格放几个连；中间那条线上再各放一个。
/// 圈大了一格只有一个连，处处被六打一：半径 5 单层撑不过 14 日晚，半径 2 四层能到 15 日早上。
const RING: i32 = 2;
const DEEP: usize = 4;
/// 被围的炮离师部这么近就开火，不再往里撤。
const GUN_IN: i32 = 5;
/// 预备队管阵地外多远的敌人；数兵力时看周围 PACK 格。
const SORTIE: i32 = 3;
const PACK: i32 = 4;
/// 附近己方兵力达到敌人的多少倍，预备队 / 援军才上。
const EDGE_IN: f64 = 1.0;
const EDGE_RELIEF: f64 = 1.1;
/// 援军看多远以内的敌人算“附近”。
const FRONT: i32 = 5;

/// 援军开战后先抱团这么多回合（8 小时）再出发；一开战就走会在夜里被分头吃掉。
const WAIT: i32 = 8 * 16;

#[derive(Default)]
pub struct Ai {
    /// 被围部队分到的阵地。
    post: HashMap<String, Axial>,
    ring: Vec<Axial>,
    digger: crate::ai::digging::Digger,
    hauler: crate::ai::hauling::Hauler,
}

impl Ai {
    pub fn plan(&mut self, w: &mut World, me: Faction) -> Vec<Order> {
        let camp = w.terrain.campaign;
        let target = match camp.map(|c| c.goal) {
            Some(Goal::Encircle { target, .. }) if me == Faction::Blue => target,
            // 别的地图没有“被围部队”，全体按守大本营打
            _ => "",
        };
        let hq = w.terrain.hq(me);
        if self.ring.is_empty() {
            self.ring = ring(w, camp, me, target, hq);
        }
        let foes: Vec<(Axial, f64)> = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && is_combat(u.kind)).map(|u| (u.pos, power(u))).collect();
        let (mut inside, mut relief, mut guns) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..w.units.len() {
            let u = &w.units[i];
            if u.faction != me || u.strength <= 0.0 || !is_combat(u.kind) || w.is_routing(&u.id) {
                continue;
            }
            match (u.kind, u.id.starts_with(target)) {
                (UnitKind::Artillery, _) => guns.push(i),
                (_, true) => inside.push(i),
                _ => relief.push(i),
            }
        }
        let mut orders = Vec::new();
        self.hold_ring(w, me, hq, &inside, &foes, &mut orders);
        self.digger.face_out(w, &inside, hq, &mut orders);
        self.hauler.plan(w, me, &mut orders);
        // 援军的目标：离自己最近的被围连；一个都不剩就去师部
        let pocket: Vec<Axial> = inside.iter().map(|&i| w.units[i].pos).collect();
        self.break_in(w, me, hq, &relief, &pocket, &foes, &mut orders);
        for i in guns {
            self.gun(w, me, hq, i, target, &foes, &relief, &mut orders);
        }
        orders
    }

    fn hold_ring(&mut self, w: &mut World, me: Faction, hq: Axial, team: &[usize], foes: &[(Axial, f64)], orders: &mut Vec<Order>) {
        let alive: HashSet<&str> = team.iter().map(|&i| w.units[i].id.as_str()).collect();
        self.post.retain(|id, _| alive.contains(id.as_str()));
        let mut held: HashMap<Axial, usize> = HashMap::new();
        for &p in self.post.values() {
            *held.entry(p).or_default() += 1;
        }
        // 空着的阵地：外圈在前；每处派最近的没岗位的连
        let mut free: Vec<usize> = team.iter().copied().filter(|&i| !self.post.contains_key(&w.units[i].id)).collect();
        for &p in &self.ring {
            if free.is_empty() {
                break;
            }
            if held.get(&p).copied().unwrap_or(0) >= self.ring.iter().filter(|&&x| x == p).count() {
                continue;
            }
            let k = (0..free.len()).min_by_key(|&k| (hex_distance(w.units[free[k]].pos, p), free[k])).unwrap();
            self.post.insert(w.units[free.swap_remove(k)].id.clone(), p);
            *held.entry(p).or_default() += 1;
        }
        free.sort_unstable();
        let mut taken: HashMap<Axial, usize> = HashMap::new();
        let friends: Vec<(Axial, f64)> = team.iter().map(|&i| (w.units[i].pos, power(&w.units[i]))).collect();
        for &i in team {
            let pos = w.units[i].pos;
            if let Some(&p) = self.post.get(&w.units[i].id) {
                walk(w, me, i, p, orders);
                continue;
            }
            // 预备队：阵地边上有打得过的敌人就反击，否则回师部附近待命
            let prey = foes
                .iter()
                .filter(|f| self.ring.iter().any(|&p| hex_distance(p, f.0) <= SORTIE) && taken.get(&f.0).copied().unwrap_or(0) < 3)
                .min_by_key(|f| (hex_distance(f.0, pos), f.0.q, f.0.r))
                .map(|f| f.0);
            match prey {
                Some(t) if near(&friends, t, PACK) >= near(foes, t, 2) * EDGE_IN => {
                    *taken.entry(t).or_default() += 1;
                    walk(w, me, i, t, orders);
                }
                _ if hex_distance(pos, hq) > 3 => walk(w, me, i, hq, orders),
                _ => hold(w, i, orders),
            }
        }
    }

    fn break_in(&self, w: &mut World, me: Faction, hq: Axial, team: &[usize], pocket: &[Axial], foes: &[(Axial, f64)], orders: &mut Vec<Order>) {
        let friends: Vec<(Axial, f64)> = team.iter().map(|&i| (w.units[i].pos, power(&w.units[i]))).collect();
        // 出发以前，各批围着自己的补给点站成一团挖工事
        let wait = w.tick < w.terrain.campaign.map_or(0, |c| c.start_tick) + WAIT;
        let mut full: HashSet<Axial> = HashSet::new();
        for &i in team {
            let pos = w.units[i].pos;
            if wait {
                let base = w.depot_for(&w.units[i]).unwrap_or(pos);
                let spot = (0..12).flat_map(|r| disc(base, r)).find(|&p| !full.contains(&p) && w.terrain.connected(p, base) && w.terrain.cell(p).is_some());
                if let Some(p) = spot {
                    full.insert(p);
                    walk(w, me, i, p, orders);
                }
                continue;
            }
            let goal = pocket.iter().copied().min_by_key(|&p| (hex_distance(p, pos), p.q, p.r)).unwrap_or(hq);
            let foe = foes.iter().filter(|f| hex_distance(f.0, pos) <= FRONT).min_by_key(|f| (hex_distance(f.0, pos) * 2 + hex_distance(f.0, goal), f.0.q, f.0.r)).map(|f| f.0);
            match foe {
                // 身边有敌人：压得过就打，压不过就原地挖工事等人
                Some(t) if near(&friends, t, PACK) >= near(foes, t, 3) * EDGE_RELIEF => walk(w, me, i, t, orders),
                Some(_) => hold(w, i, orders),
                None if hex_distance(pos, goal) <= 1 => hold(w, i, orders),
                None => walk(w, me, i, goal, orders),
            }
        }
    }

    /// 炮兵：射程里有敌人就打最扎堆的一格；被围的炮收到师部，援军的炮跟着自己那一批走。
    #[allow(clippy::too_many_arguments)]
    fn gun(&self, w: &mut World, me: Faction, hq: Axial, i: usize, target: &str, foes: &[(Axial, f64)], relief: &[usize], orders: &mut Vec<Order>) {
        let (pos, range) = (w.units[i].pos, tpl(UnitKind::Artillery).range);
        let inside = w.units[i].id.starts_with(target);
        let shot = foes.iter().filter(|f| (2..=range).contains(&hex_distance(f.0, pos))).max_by(|a, b| near(foes, a.0, 0).total_cmp(&near(foes, b.0, 0)).then((b.0.q, b.0.r).cmp(&(a.0.q, a.0.r)))).map(|f| f.0);
        // 被围的炮先撤进阵地再开火
        if let Some(t) = shot.filter(|_| !inside || hex_distance(pos, hq) <= GUN_IN) {
            orders.push(Order { unit: w.units[i].id.clone(), bombard: Some(t), ..Default::default() });
            return;
        }
        if inside {
            if hex_distance(pos, hq) > 2 { walk(w, me, i, hq, orders) } else { hold(w, i, orders) }
            return;
        }
        let batch = w.units[i].id.split('-').next().unwrap_or("").to_string();
        let lead = relief.iter().filter(|&&k| w.units[k].id.starts_with(&batch)).map(|&k| w.units[k].pos).min_by_key(|&p| (hex_distance(p, pos), p.q, p.r));
        match lead {
            Some(p) if hex_distance(p, pos) > 2 => walk(w, me, i, p, orders),
            _ => hold(w, i, orders),
        }
    }
}

/// 环形阵地：到「师部—补给点」连线的距离正好是 RING 的格子，再加里面一圈；补给点本身排第一。
fn ring(w: &World, camp: Option<&'static Campaign>, me: Faction, target: &str, hq: Axial) -> Vec<Axial> {
    let depot = camp.and_then(|c| c.depots.iter().find(|d| d.faction == me && d.prefix == target)).map(|d| offset_to_axial(d.at.0, d.at.1));
    let mut axis = vec![hq];
    if let Some(d) = depot {
        let n = hex_distance(hq, d).max(1);
        axis = w.tiles.iter().map(|t| t.pos).filter(|&p| hex_distance(p, hq) + hex_distance(p, d) == n).collect();
    }
    let off = |p: Axial| axis.iter().map(|&a| hex_distance(a, p)).min().unwrap_or(99);
    let layer = |k: i32| {
        let mut v: Vec<Axial> = w.tiles.iter().map(|t| t.pos).filter(|&p| off(p) == k && w.terrain.connected(p, hq)).collect();
        v.sort_by_key(|p| (p.r, p.q));
        v
    };
    let mut out: Vec<Axial> = depot.into_iter().chain([hq]).collect();
    for _ in 0..DEEP {
        out.extend(layer(RING));
    }
    out.extend(layer(0));
    out
}

/// 离 `c` 正好 r 格的一圈。
fn disc(c: Axial, r: i32) -> Vec<Axial> {
    let mut v = Vec::new();
    for q in -r..=r {
        for s in -r..=r {
            let p = Axial { q: c.q + q, r: c.r + s };
            if hex_distance(p, c) == r {
                v.push(p);
            }
        }
    }
    v
}

/// 折算兵力：满编 = 100。
fn power(u: &Unit) -> f64 {
    u.strength / tpl(u.kind).max_strength * 100.0
}

fn near(v: &[(Axial, f64)], p: Axial, r: i32) -> f64 {
    v.iter().filter(|x| hex_distance(x.0, p) <= r).map(|x| x.1).sum()
}

fn hold(w: &World, i: usize, orders: &mut Vec<Order>) {
    if !w.units[i].path.is_empty() {
        orders.push(Order { unit: w.units[i].id.clone(), hold: true, ..Default::default() });
    }
}

/// 往 `to` 走；路线终点没变就不重新下令（不然行军进度清零）。
fn walk(w: &mut World, me: Faction, i: usize, to: Axial, orders: &mut Vec<Order>) {
    let pos = w.units[i].pos;
    if pos == to {
        return hold(w, i, orders);
    }
    if w.units[i].path.last() == Some(&to) {
        return;
    }
    let path = w.find_route(pos, me, to);
    if !path.is_empty() {
        orders.push(Order { unit: w.units[i].id.clone(), path: Some(path), ..Default::default() });
    }
}
