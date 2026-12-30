//! 每 2.5 小时打印一次双方位置。用法：campaign_trace <日军 AI> <国军 AI> [战役 ID]
use project571_rs::arena::{brain_by_id, fogged_world};
use project571_rs::engine::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let c = project571_rs::campaign::by_id(a.get(3).map_or("wenzhou1941", |s| s)).expect("没有这个战役");
    let mut w = World::new_campaign(c, 1000, 3);
    w.ai_external = true;
    let (mut b, mut r) = (brain_by_id(&a[1]).unwrap(), brain_by_id(&a[2]).unwrap());
    while w.winner.is_none() {
        if (w.tick - c.start_tick) % 40 == 0 {
            let f = |s: Faction| w.units.iter().filter(|u| u.faction == s && is_combat(u.kind)).map(|u| { let p = axial_to_offset(u.pos); format!("{},{}:{:.0}", p.0, p.1, u.strength) }).collect::<Vec<_>>().join(" ");
            println!("{} 日 {}\n              国 {}", c.clock(w.tick), f(Faction::Blue), f(Faction::Red));
        }
        let ob = b.plan(&mut fogged_world(&w, Faction::Blue, 11), Faction::Blue);
        let or = r.plan(&mut fogged_world(&w, Faction::Red, 29), Faction::Red);
        w.apply_orders(Faction::Blue, &ob);
        w.apply_orders(Faction::Red, &or);
        w.advance();
    }
    println!("{}", w.win_reason);
}
