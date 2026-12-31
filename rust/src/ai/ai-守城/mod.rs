//! ai-守城：给战役的守方用。外围各连依次阻击、见势不妙就往城里撤；敌人逼近城区时外围回援，城里只留两个连守中心，其余在城外反击；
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
/// 敌人离城心这么近（或者已经绕到自己和城之间），外围各连就回援；身边有敌人的先打自己的仗。
const ALARM: i32 = 14;
/// 城里最多留这么多连，多出来的在城外机动：附近兵力不输给敌人就一起扑上去，否则原地守。
const CORE: usize = 2;
/// 机动队管城心这么远以内的敌人；数兵力时看自己周围 PACK 格。
const SORTIE: i32 = 12;
const PACK: i32 = 4;
/// 中心格守军兵力低于这个数，就从城里别处补一个连上去。
const FEED: f64 = 60.0;

#[derive(Default)]
pub struct Ai {
    /// 外围连现在守的格子；没有 = 已经归城防。
    stand: HashMap<String, Axial>,
    /// 城防连分到的格子。
    post: HashMap<String, Axial>,
    started: bool,
    digger: crate::ai::digging::Digger,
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
        let alarm = foes.iter().map(|f| hex_distance(f.0, hq)).min().unwrap_or(i32::MAX);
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
            } else if !close && alarm <= ALARM.max(hex_distance(pos, hq) - 1) {
                self.stand.remove(&id);
                garrison.push(i);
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
        // 已经有岗位的优先留下，其次是离城近的
        garrison.sort_by_key(|&i| (!self.post.contains_key(&w.units[i].id), hex_distance(w.units[i].pos, hq), w.units[i].id.clone()));
        let strikers = garrison.split_off(CORE.min(garrison.len()));
        for &i in &strikers {
            self.post.remove(&w.units[i].id);
        }
        self.strike(w, me, hq, &strikers, &foes, &mut orders);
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
        // 城区一圈朝外挖；外围阵地敌人从哪来说不准，交给引擎自动
        let near: Vec<usize> = mine.iter().copied().filter(|&i| hex_distance(w.units[i].pos, hq) <= GARRISON && !w.is_routing(&w.units[i].id)).collect();
        self.digger.face_out(w, &near, hq, &mut orders);
        orders
    }

    /// 城外机动队：扑向最近的敌人；人不够就往城边靠拢等人。
    fn strike(&self, w: &mut World, me: Faction, hq: Axial, team: &[usize], foes: &[(Axial, f64)], orders: &mut Vec<Order>) {
        let posts: Vec<(Axial, f64)> = team.iter().map(|&i| (w.units[i].pos, w.units[i].strength / tpl(w.units[i].kind).max_strength * 100.0)).collect();
        for &i in team {
            let pos = w.units[i].pos;
            let target = foes.iter().filter(|f| hex_distance(f.0, hq) <= SORTIE).min_by_key(|f| (hex_distance(f.0, pos), f.0.q, f.0.r)).map(|f| f.0);
            let Some(t) = target else {
                if hex_distance(pos, hq) > GARRISON + 1 {
                    let mut path = w.find_route(pos, me, hq);
                    path.truncate(path.len().saturating_sub(GARRISON as usize));
                    go(w, i, path, orders);
                } else {
                    hold(w, i, orders);
                }
                continue;
            };
            let ours: f64 = posts.iter().filter(|p| hex_distance(p.0, pos) <= PACK).map(|p| p.1).sum();
            let theirs: f64 = foes.iter().filter(|f| hex_distance(f.0, t) <= 2).map(|f| f.1).sum();
            if ours >= theirs || hex_distance(pos, t) > PACK + 2 {
                let path = w.find_route(pos, me, t);
                go(w, i, path, orders);
            } else {
                hold(w, i, orders);
            }
        }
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
