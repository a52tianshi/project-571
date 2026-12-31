//! 指挥运输队（`Order::deliver` 等）：先救正在打仗的连，没人缺就跟在部队后面待命，少跑回头路。

use crate::engine::*;
use std::collections::{HashMap, HashSet};

/// 缺口到上限的这么多才值得送。
const GAP: f64 = 0.25;
/// 这么近有敌人的连算在打仗，缺口按 FIGHT 倍算。
const FRONT: i32 = 4;
const FIGHT: f64 = 2.0;
/// 每远一格，缺口打这么多折扣。
const FAR: f64 = 0.01;
/// 待命时离敌人至少这么远（2 格内会自动逃跑、命令作废）。
const CLEAR: i32 = 6;

#[derive(Default)]
pub struct Hauler {
    /// 正在给谁送。
    job: HashMap<String, String>,
    /// 待命的位置。
    wait: HashMap<String, Axial>,
}

impl Hauler {
    pub fn plan(&mut self, w: &mut World, me: Faction, orders: &mut Vec<Order>) {
        let foes: Vec<Axial> = w.units.iter().filter(|u| u.faction != me && u.strength > 0.0 && is_combat(u.kind)).map(|u| u.pos).collect();
        let foe_near = |p: Axial| foes.iter().map(|&f| hex_distance(f, p)).min().unwrap_or(i32::MAX);
        let troops: Vec<(usize, f64, i32)> = (0..w.units.len())
            .filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && is_combat(w.units[i].kind))
            .map(|i| {
                let u = &w.units[i];
                (i, 1.0 - u.supply / tpl(u.kind).max_supply, foe_near(u.pos))
            })
            .collect();
        let carts: Vec<usize> = (0..w.units.len()).filter(|&i| w.units[i].faction == me && w.units[i].strength > 0.0 && w.units[i].kind == UnitKind::Transport).collect();
        // 送到了（不缺了）、连没了、车空了的，派单作废
        let gap: HashMap<&str, f64> = troops.iter().map(|t| (w.units[t.0].id.as_str(), t.1)).collect();
        let loaded: HashSet<&str> = carts.iter().filter(|&&i| w.units[i].supply > 0.0).map(|&i| w.units[i].id.as_str()).collect();
        self.job.retain(|c, t| loaded.contains(c.as_str()) && gap.get(t.as_str()).is_some_and(|&g| g >= GAP));
        let mut taken: HashSet<String> = self.job.values().cloned().collect();
        for i in carts {
            let (id, pos, supply) = (w.units[i].id.clone(), w.units[i].pos, w.units[i].supply);
            if supply <= 0.0 {
                // 空车：交回引擎，自己回去装货
                if self.wait.remove(&id).is_some() {
                    orders.push(Order { unit: id, deliver: Some(String::new()), ..Default::default() });
                }
                continue;
            }
            if self.job.contains_key(&id) {
                continue;
            }
            let line: Vec<&(usize, f64, i32)> = troops.iter().filter(|t| w.same_line(&w.units[t.0], &w.units[i])).collect();
            let score = |t: &(usize, f64, i32)| t.1 * if t.2 <= FRONT { FIGHT } else { 1.0 } - hex_distance(w.units[t.0].pos, pos) as f64 * FAR;
            let pick = line.iter().filter(|t| t.1 >= GAP && !taken.contains(&w.units[t.0].id)).max_by(|a, b| score(a).total_cmp(&score(b)).then(b.0.cmp(&a.0)));
            if let Some(t) = pick {
                let to = w.units[t.0].id.clone();
                taken.insert(to.clone());
                self.wait.remove(&id);
                self.job.insert(id.clone(), to.clone());
                orders.push(Order { unit: id, deliver: Some(to), ..Default::default() });
                continue;
            }
            // 没人缺：跟到离自己最近、又离敌人够远的本队旁边等着
            let spot = line.iter().filter(|t| t.2 >= CLEAR).map(|t| (t.2, hex_distance(w.units[t.0].pos, pos), w.units[t.0].pos)).min_by_key(|x| (x.0, x.1, x.2.q, x.2.r)).map(|x| x.2);
            if let Some(p) = spot {
                let old = self.wait.get(&id).copied();
                if old.is_none_or(|o| hex_distance(o, p) > 3 || foe_near(o) < CLEAR) {
                    self.wait.insert(id.clone(), p);
                    orders.push(Order { unit: id, move_to: Some(p), ..Default::default() });
                }
            }
        }
    }
}
