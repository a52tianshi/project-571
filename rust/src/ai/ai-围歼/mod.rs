//! ai-围歼：给「围歼对解围」战役的红方用（孟良崮的解放军）。
//! 主攻：把看得见的敌连按“好不好打”排队，一处凑够几个连、从几个方向同时上；组织度或兵力打低的换下来，后面的补上。
//! 阻援：各部队盯着包围圈外的敌人，插到它和包围圈之间挖工事挡住，压得过才打。
//! 只看自己在迷雾下看得见的东西；敌人算不算“圈里的”按位置分，不看番号。

use crate::campaign::Goal;
use crate::engine::*;
use std::collections::{HashMap, HashSet};

pub const ID: &str = "ai-围歼";
pub const NAME: &str = "四面压缩·围点打援";

/// 离「敌师部—敌补给点」连线这么近的敌人算圈里的。
const POCKET: i32 = 9;
/// 一处最多派几个连，最少凑齐几个连到跟前才一起上。
const GANG: usize = 6;
const QUORUM: usize = 3;
/// 离目标几格以内算到了跟前。
const READY: i32 = 2;
/// 组织度低于上限的这个比例、或兵力低于 WORN，就退下来休整；恢复到 FRESH 再上。
const TIRED: f64 = 0.4;
const FRESH: f64 = 0.8;
const WORN: f64 = 25.0;
/// 阻援的部队（自己的编制）：2、3、7、10 纵、鲁南军区，加 1 纵 3 师。原地堵路；附近兵力达到敌人这么多倍才主动打。
const SCREENS: [&str; 6] = ["r02-", "r03-", "r07-", "r10-", "r90-", "r01-3"];
/// 敌人比自己更靠近包围圈这么多格，就算被绕过去了，往回撤着堵。
const SLIP: i32 = 2;
/// 看不见敌人时最远守到离包围圈几格；从图边赶来的先走到这个距离。
const SCREEN: i32 = 45;
const EDGE: f64 = 1.5;

#[derive(Default)]
pub struct Ai {
    /// 正在休整的连。
    resting: HashSet<String>,
    axis: Vec<Axial>,
}

impl Ai {
    pub fn plan(&mut self, w: &mut World, me: Faction) -> Vec<Order> {
        let hill = w.terrain.hq(me.enemy());
        if self.axis.is_empty() {
            // 敌师部到它的补给点：地图上公开的地名
            let depot = w.terrain.campaign.and_then(|c| match c.goal {
                Goal::Encircle { target, .. } if me == Faction::Red => c.depots.iter().find(|d| d.prefix == target).map(|d| offset_to_axial(d.at.0, d.at.1)),
                _ => None,
            });
            let d = depot.unwrap_or(hill);
            let n = hex_distance(hill, d);
            self.axis = w.tiles.iter().map(|t| t.pos).filter(|&p| hex_distance(p, hill) + hex_distance(p, d) == n).collect();
        }
        let axis = self.axis.clone();
        let off = |p: Axial| axis.iter().map(|&a| hex_distance(a, p)).min().unwrap_or(99);
        let foes: Vec<Foe> = w
            .units
            .iter()
            .filter(|u| u.faction != me && u.strength > 0.0 && is_combat(u.kind))
            .map(|u| Foe { pos: u.pos, power: power(u), dug: u.entrench as f64 / ENTRENCH_MAX as f64 })
            .collect();
        let (mut main, mut screen, mut guns) = (Vec::new(), Vec::new(), Vec::new());
        let mut orders = Vec::new();
        for i in 0..w.units.len() {
            let u = &w.units[i];
            if u.faction != me || u.strength <= 0.0 || !is_combat(u.kind) || w.is_routing(&u.id) {
                continue;
            }
            if u.kind == UnitKind::Artillery {
                guns.push(i);
                continue;
            }
            let org = u.morale / org_max(u.kind);
            if org < TIRED || u.strength < WORN {
                self.resting.insert(u.id.clone());
            } else if org >= FRESH {
                self.resting.remove(&u.id);
            }
            // 打残的留在后面，敌人找上门才还手
            if self.resting.contains(&u.id) || u.strength < WORN {
                self.rest(w, me, i, &foes, &mut orders);
            } else if SCREENS.iter().any(|p| u.id.starts_with(p)) {
                screen.push(i);
            } else {
                main.push(i);
            }
        }
        // 外围敌人先交给阻援的；主攻的只管圈里的和挡在路上的
        let (inner, outer): (Vec<Foe>, Vec<Foe>) = foes.iter().copied().partition(|f| off(f.pos) <= POCKET);
        self.assault(w, me, &main, &inner, &outer, &mut orders);
        self.block(w, me, &screen, &outer, &off, &mut orders);
        for i in guns {
            gun(w, me, i, hill, &foes, &mut orders);
        }
        orders
    }

    fn rest(&self, w: &mut World, me: Faction, i: usize, foes: &[Foe], orders: &mut Vec<Order>) {
        let pos = w.units[i].pos;
        let Some(f) = foes.iter().filter(|f| hex_distance(f.pos, pos) <= 3).min_by_key(|f| (hex_distance(f.pos, pos), f.pos.q, f.pos.r)) else {
            return hold(w, i, orders);
        };
        // 往远离敌人的方向退几格
        let away = (0..6).map(|_| ()).fold(pos, |p, _| p.neighbors().into_iter().filter(|&n| w.terrain.cell(n).is_some() && !w.terrain.cliff(p, n)).max_by_key(|&n| (hex_distance(n, f.pos), -n.q, -n.r)).unwrap_or(p));
        walk(w, me, i, away, orders);
    }

    fn assault(&self, w: &mut World, me: Faction, team: &[usize], inner: &[Foe], outer: &[Foe], orders: &mut Vec<Order>) {
        // 每个有敌人的格子合成一个目标：越弱、工事越浅、离我们越近越先打
        let mut cells: HashMap<Axial, (f64, f64)> = HashMap::new();
        let block: Vec<Foe> = outer.iter().copied().filter(|f| team.iter().any(|&i| hex_distance(w.units[i].pos, f.pos) <= 3)).collect();
        for f in inner.iter().chain(&block) {
            let e = cells.entry(f.pos).or_default();
            e.0 += f.power;
            e.1 = e.1.max(f.dug);
        }
        let pos: Vec<Axial> = team.iter().map(|&i| w.units[i].pos).collect();
        let mut list: Vec<(f64, Axial, f64)> = cells
            .iter()
            .map(|(&p, &(pw, dug))| {
                let ours = pos.iter().filter(|&&q| hex_distance(q, p) <= 4).count() as f64;
                let far = pos.iter().map(|&q| hex_distance(q, p)).min().unwrap_or(99) as f64;
                (pw * (1.0 + dug) - ours.min(12.0) * 15.0 + far * 20.0, p, pw)
            })
            .collect();
        list.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1.q, a.1.r).cmp(&(b.1.q, b.1.r))));
        let mut free: Vec<usize> = team.to_vec();
        for &(_, t, _) in &list {
            if free.is_empty() {
                break;
            }
            free.sort_by_key(|&i| (hex_distance(w.units[i].pos, t), i));
            let gang: Vec<usize> = free.drain(..GANG.min(free.len())).collect();
            let ready = gang.iter().filter(|&&i| hex_distance(w.units[i].pos, t) <= READY).count();
            for &i in &gang {
                let d = hex_distance(w.units[i].pos, t);
                if ready >= QUORUM || d > READY {
                    walk(w, me, i, t, orders);
                } else {
                    // 先到的停在 2 格外，用步枪火力压着等人
                    hold(w, i, orders);
                }
            }
        }
        // 看不见敌人，或者轮不上的：往包围圈靠，贴到前沿后面当第二梯队
        for i in free {
            let p = w.units[i].pos;
            let goal = self.axis.iter().copied().min_by_key(|&a| (hex_distance(a, p), a.q, a.r)).unwrap_or(p);
            let near = list.iter().any(|x| hex_distance(x.1, p) <= 4);
            if near || p == goal { hold(w, i, orders) } else { walk(w, me, i, goal, orders) }
        }
    }

    fn block(&self, w: &mut World, me: Faction, team: &[usize], outer: &[Foe], off: &dyn Fn(Axial) -> i32, orders: &mut Vec<Order>) {
        let ours: Vec<(Axial, f64)> = team.iter().map(|&i| (w.units[i].pos, power(&w.units[i]))).collect();
        let sum = |v: &mut dyn Iterator<Item = (Axial, f64)>, p: Axial, r: i32| v.filter(|x| hex_distance(x.0, p) <= r).map(|x| x.1).sum::<f64>();
        for &i in team {
            let pos = w.units[i].pos;
            let foe = outer.iter().min_by_key(|f| (hex_distance(f.pos, pos), f.pos.q, f.pos.r)).map(|f| f.pos);
            match foe {
                Some(t) if hex_distance(t, pos) <= 5 => {
                    let (a, b) = (sum(&mut ours.iter().copied(), t, 4), sum(&mut outer.iter().map(|f| (f.pos, f.power)), t, 2));
                    if a >= b * EDGE { walk(w, me, i, t, orders) } else { hold(w, i, orders) }
                }
                _ if off(pos) > SCREEN || foe.is_some_and(|t| hex_distance(t, pos) <= 14 && off(t) + SLIP < off(pos)) => {
                    let goal = self.axis.iter().copied().min_by_key(|&a| (hex_distance(a, pos), a.q, a.r)).unwrap_or(pos);
                    walk(w, me, i, goal, orders);
                }
                _ => hold(w, i, orders),
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Foe {
    pos: Axial,
    power: f64,
    dug: f64,
}

/// 炮兵：射程里打最扎堆的一格；没有就跟到离最近的敌人 8 格处。
fn gun(w: &mut World, me: Faction, i: usize, hill: Axial, foes: &[Foe], orders: &mut Vec<Order>) {
    let (pos, range) = (w.units[i].pos, tpl(UnitKind::Artillery).range);
    let pack = |p: Axial| foes.iter().filter(|f| f.pos == p).map(|f| f.power).sum::<f64>();
    if let Some(f) = foes.iter().filter(|f| (2..=range).contains(&hex_distance(f.pos, pos))).max_by(|a, b| pack(a.pos).total_cmp(&pack(b.pos)).then((b.pos.q, b.pos.r).cmp(&(a.pos.q, a.pos.r)))) {
        orders.push(Order { unit: w.units[i].id.clone(), bombard: Some(f.pos), ..Default::default() });
        return;
    }
    if hex_distance(pos, hill) > 8 { walk(w, me, i, hill, orders) } else { hold(w, i, orders) }
}

/// 折算兵力：满编 = 100。
fn power(u: &Unit) -> f64 {
    u.strength / tpl(u.kind).max_strength * 100.0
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
