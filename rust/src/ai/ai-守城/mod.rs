//! ai-守城：给战役的守方用。外围各连依次阻击、见势不妙就往城里撤；城里的连守住中心格和四周，
//! 中心格丢了就近反扑。只看自己在迷雾下看得见的东西。

use crate::campaign::CITY;
use crate::engine::*;
use std::collections::HashMap;

pub const ID: &str = "ai-守城";
pub const NAME: &str = "层层阻击·死守城区";

/// 离城心这么近就算城防部队。
const GARRISON: i32 = 4;
/// 外围连：敌人进到这么近，且附近敌军兵力超过自己 ODDS 倍，就往城里退 STEP 格再守。
const NEAR: i32 = 3;
const ODDS: f64 = 1.3;
const STEP: usize = 6;
/// 中心格守军兵力低于这个数，就从城里别处补一个连上去。
const FEED: f64 = 60.0;

#[derive(Default)]
pub struct Ai {
    /// 外围连现在守的格子；没有 = 已经归城防。
    stand: HashMap<String, Axial>,
    /// 城防连分到的格子。
    post: HashMap<String, Axial>,
    started: bool,
}

impl Ai {
    pub fn new() -> Ai {
        Ai::default()
    }

    pub fn plan(&mut self, w: &mut World, me: Faction) -> Vec<Order> {
        let hq = w.terrain.hq(me);
        let mine: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && is_combat(w.units[i].kind)).collect();
        let foes: Vec<(Axial, f64)> = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && is_combat(u.kind)).map(|u| (u.pos, u.strength / tpl(u.kind).max_strength * 100.0)).collect();
        if !std::mem::replace(&mut self.started, true) {
            for &i in &mine {
                if hex_distance(w.units[i].pos, hq) > GARRISON {
                    self.stand.insert(w.units[i].id.clone(), w.units[i].pos);
                }
            }
        }
        let mut orders = Vec::new();
        let mut garrison = Vec::new();
        for &i in &mine {
            let (id, pos, own) = (w.units[i].id.clone(), w.units[i].pos, w.units[i].strength);
            if w.is_routing(&id) {
                self.stand.remove(&id);
                continue;
            }
            if w.zone_of(&w.units[i]).is_some() {
                hold(w, i, &mut orders);
                continue;
            }
            let Some(&at) = self.stand.get(&id) else {
                garrison.push(i);
                continue;
            };
            // 敌人贴近而且压得过自己：沿路往城里退一段，再停下来守
            let near = NEAR;
            let threat: f64 = foes.iter().filter(|f| hex_distance(f.0, pos) <= near + 2).map(|f| f.1).sum();
            let close = foes.iter().any(|f| hex_distance(f.0, pos) <= near);
            if close && threat > own * ODDS {
                let path = w.find_route(pos, me, hq);
                let k = STEP.min(path.len());
                if k == 0 || path.len() - k <= GARRISON as usize {
                    self.stand.remove(&id);
                    garrison.push(i);
                } else {
                    self.stand.insert(id.clone(), path[k - 1]);
                    go(w, i, path[..k].to_vec(), &mut orders);
                }
            } else if pos != at {
                let path = w.find_route(pos, me, at);
                go(w, i, path, &mut orders);
            } else {
                hold(w, i, &mut orders);
            }
        }
        // 城防：中心格先站人（最强的），其余挑离城心近的城区格
        let mut cells: Vec<Axial> = w.tiles.iter().map(|t| t.pos).filter(|&p| w.terrain.ground(p) == CITY || hex_distance(p, hq) <= 1 && !w.terrain.cliff(hq, p)).collect();
        cells.sort_by_key(|&p| (hex_distance(p, hq), p.q, p.r));
        self.post.retain(|id, _| garrison.iter().any(|&i| w.units[i].id == *id));
        garrison.sort_by(|&a, &b| w.units[b].strength.total_cmp(&w.units[a].strength).then(w.units[a].id.cmp(&w.units[b].id)));
        for &i in &garrison {
            let id = w.units[i].id.clone();
            if self.post.contains_key(&id) {
                continue;
            }
            let used = |p: Axial| self.post.values().filter(|&&q| q == p).count();
            let spot = if used(hq) == 0 { hq } else { cells.iter().copied().find(|&p| used(p) == 0).unwrap_or(hq) };
            self.post.insert(id, spot);
        }
        // 守中心格的伤亡大了，就从四周补上去
        let core_now: f64 = garrison.iter().filter(|&&i| self.post[&w.units[i].id] == hq).map(|&i| w.units[i].strength).sum();
        if core_now < FEED {
            if let Some(&i) = garrison.iter().filter(|&&i| self.post[&w.units[i].id] != hq).max_by(|&&a, &&b| w.units[a].strength.total_cmp(&w.units[b].strength)) {
                self.post.insert(w.units[i].id.clone(), hq);
            }
        }
        for &i in &garrison {
            let (id, pos) = (w.units[i].id.clone(), w.units[i].pos);
            let goal = self.post[&id];
            if pos == goal {
                hold(w, i, &mut orders);
            } else if hex_distance(pos, goal) == 1 && !w.terrain.cliff(pos, goal) {
                go(w, i, vec![goal], &mut orders);
            } else {
                let path = w.find_route(pos, me, goal);
                go(w, i, path, &mut orders);
            }
        }
        orders
    }
}

fn hold(w: &World, i: usize, orders: &mut Vec<Order>) {
    if !w.units[i].path.is_empty() {
        orders.push(Order { unit: w.units[i].id.clone(), hold: true, ..Default::default() });
    }
}

fn go(w: &World, i: usize, path: Vec<Axial>, orders: &mut Vec<Order>) {
    if !path.is_empty() && w.units[i].path != path {
        orders.push(Order { unit: w.units[i].id.clone(), path: Some(path), ..Default::default() });
    }
}
