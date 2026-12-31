//! 一次给几百个连下“走到那里”的命令要多久（分级指挥时会这样下令）。用法：order_probe [战役]
use project571_rs::{campaign::by_id, engine::*};
fn main() {
    let id = std::env::args().nth(1).unwrap_or("menglianggu".into());
    let c = by_id(&id).expect("没有这个战役");
    let hq = World::new_campaign(c, 1, 2).terrain.hq(Faction::Blue);
    for (f, n) in [(Faction::Red, 45), (Faction::Red, 135), (Faction::Red, 600), (Faction::Blue, 600)] {
        let mut w = World::new_campaign(c, 1, 2);
        w.ai_external = true;
        let orders: Vec<Order> = w.units.iter().filter(|u| u.faction == f && is_combat(u.kind)).take(n).map(|u| Order { unit: u.id.clone(), move_to: Some(hq), ..Default::default() }).collect();
        let t = std::time::Instant::now();
        let bad = w.apply_orders(f, &orders).len();
        println!("{} {} 个连：{:.0} 毫秒，拒收 {bad}", c.side_name(f), orders.len(), t.elapsed().as_secs_f64() * 1000.0);
    }
}
