//! 僵持诊断：在本进程里模拟“外部指挥”的实时对战（双方用内置流派出招），统计每回合移动的连数、
//! “敌我同时抢同一空格而都不进”的次数，以及双方前沿最近距离。
use project571_rs::engine::*;
use std::collections::HashMap;

fn main() {
    let n: i32 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(1000);
    let doc = std::env::args().nth(2).and_then(|s| Doctrine::parse(&s)).unwrap_or(Doctrine::Dispersed);
    let mut w = World::new_scaled_seeded(GameMode::Eve, doc, doc, n, 11, 12);
    w.ai_external = true;
    for t in 1..=160 {
        for side in [Faction::Blue, Faction::Red] {
            let units: Vec<Unit> = w.units.iter().map(|u| {
                let mut c = u.clone();
                if u.faction != side { c.path.clear(); c.bombard_target = None; c.move_progress = 0; }
                c
            }).collect();
            let mut local = World::from_units(GameMode::Ext, w.cols, w.rows, w.tick, w.per_side, units, t as u64, 7);
            let orders = local.plan_ai_orders(side, doc);
            w.apply_orders(side, &orders);
        }
        let before: HashMap<String, Axial> = w.units.iter().map(|u| (u.id.clone(), u.pos)).collect();
        w.advance();
        let moved = w.units.iter().filter(|u| before.get(&u.id) != Some(&u.pos)).count();
        if t % 10 == 0 {
            let blue: Vec<Axial> = w.units.iter().filter(|u| u.faction == Faction::Blue).map(|u| u.pos).collect();
            let red: Vec<Axial> = w.units.iter().filter(|u| u.faction == Faction::Red).map(|u| u.pos).collect();
            let mind = blue.iter().take(400).flat_map(|b| red.iter().map(move |r| hex_distance(*b, *r))).min().unwrap_or(99);
            let melee = w.events.iter().filter(|e| e.kind == "melee").count();
            println!("t{t:>3} 本回合移动 {moved:>4} 连｜近战 {melee:>3} 处｜双方最近距离 {mind}｜剩余 蓝{} 红{}", blue.len(), red.len());
        }
        if w.winner.is_some() { println!("结束：第 {t} 回合 {:?}", w.winner); break; }
    }
}
