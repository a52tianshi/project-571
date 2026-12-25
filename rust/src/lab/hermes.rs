//! AI 擂台选手「Hermes」（id: `lab-hermes`）。只改这个文件。
//! 接口：每回合用迷雾下还原的局面 `w`（只含看得见的敌军）为 `me` 出命令。
//! 起点是最简单的打法：全军向敌方大本营推进（炮兵停着时引擎会自动轰射程内最近的敌人）。

use crate::engine::*;

pub const ID: &str = "lab-hermes";
pub const NAME: &str = "Hermes";

pub struct Ai {
    tick: i32,
}

impl Default for Ai {
    fn default() -> Self {
        Self::new()
    }
}

impl Ai {
    pub fn new() -> Ai {
        Ai { tick: 0 }
    }

    pub fn plan(&mut self, w: &World, me: Faction) -> Vec<Order> {
        self.tick += 1;
        let foe_hq = headquarters(w.cols, w.rows, me.enemy());
        let mut orders = Vec::new();
        if self.tick % 10 != 1 {
            return orders;
        }
        for u in w.units.iter().filter(|u| u.faction == me && u.strength > 0.0) {
            orders.push(Order { unit: u.id.clone(), move_to: Some(foe_hq), ..Default::default() });
        }
        orders
    }
}
