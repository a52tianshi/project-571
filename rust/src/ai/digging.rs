//! 守阵地的 AI 共用：给停着的连下令战壕朝哪面挖（`Order::dig`）。
//! 2 格内有敌人（近战、直射都打得到）：朝其中防护最浅的那面挖；
//! 没有：没有友军挡着的几面都算外侧，轮流挖防护最浅的那面（一样浅先挖背着圆心的）。

use crate::engine::*;
use std::collections::HashMap;

/// 多近的敌人算正在威胁这格：步兵直射打 2 格。
const REACH: i32 = 2;

#[derive(Default)]
pub struct Digger {
    /// 上次给每个连下的令：在哪一格、朝哪面。没变就不重复发。
    sent: HashMap<String, (Axial, i32)>,
}

impl Digger {
    /// `team` 里停着、这回合也没被派去别处的连，按以 `center` 为圆心的阵地挖。
    pub fn face_out(&mut self, w: &World, team: &[usize], center: Axial, orders: &mut Vec<Order>) {
        let leaving: std::collections::HashSet<String> = orders.iter().filter(|o| o.path.is_some() || o.move_to.is_some()).map(|o| o.unit.clone()).collect();
        let foes: Vec<Axial> = w.units.iter().filter(|u| u.strength > 0.0 && is_combat(u.kind) && team.first().is_some_and(|&i| u.faction != w.units[i].faction)).map(|u| u.pos).collect();
        // 友军站着的格子：阵地内侧
        let held: std::collections::HashSet<Axial> = team.iter().map(|&i| w.units[i].pos).collect();
        for &i in team {
            let u = &w.units[i];
            let stays = u.path.is_empty() || orders.iter().any(|o| o.hold && o.unit == u.id);
            if !stays || leaving.contains(&u.id) {
                self.sent.remove(&u.id);
                continue;
            }
            let d = face(w, u, center, &foes, &held).map_or(-1, |d| d as i32);
            if self.sent.get(&u.id) != Some(&(u.pos, d)) {
                self.sent.insert(u.id.clone(), (u.pos, d));
                orders.push(Order { unit: u.id.clone(), dig: Some(d), ..Default::default() });
            }
        }
    }
}

fn face(w: &World, u: &Unit, center: Axial, foes: &[Axial], held: &std::collections::HashSet<Axial>) -> Option<usize> {
    let (c, r) = axial_to_offset(u.pos);
    let dug = &(c >= 0 && r >= 0 && c < w.cols && r < w.rows).then(|| w.tiles.dug((r * w.cols + c) as usize))?;
    let near = foes.iter().filter(|&&p| hex_distance(p, u.pos) <= REACH).filter_map(|&p| hex_dir_toward(u.pos, p));
    let out = hex_dir_toward(center, u.pos);
    near.min_by_key(|&d| (trench_from(dug, d), d)).or_else(|| {
        let nb = u.pos.neighbors();
        // 离“正朝外”差几个方向
        let turn = |d: usize| out.map_or(0, |o| (d + 6 - o).min(o + 6 - d).min(d.abs_diff(o)));
        (0..6).filter(|&d| !held.contains(&nb[d]) && !w.terrain.cliff(u.pos, nb[d])).min_by_key(|&d| (trench_from(dug, d), turn(d), d)).or(out)
    })
}
