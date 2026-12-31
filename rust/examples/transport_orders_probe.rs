//! 哪些 AI 会给运输队下命令、被拒多少。用法：cargo run --release --example transport_orders_probe
use project571_rs::arena::{all_builtin_ais, brain_by_id, fogged_world};
use project571_rs::engine::*;
fn main() {
    for (id, _) in all_builtin_ais() {
        let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 5, 6);
        w.ai_external = true;
        let (mut b, mut r) = (brain_by_id(id).unwrap(), brain_by_id("recon").unwrap());
        let (mut n, mut bad) = (0, 0);
        for _ in 0..600 {
            if w.winner.is_some() { break }
            let ob = b.plan(&mut fogged_world(&w, Faction::Blue, 1), Faction::Blue);
            let or = r.plan(&mut fogged_world(&w, Faction::Red, 2), Faction::Red);
            n += ob.iter().filter(|o| o.unit.contains("-trn-")).count();
            bad += w.apply_orders(Faction::Blue, &ob).iter().filter(|x| x.contains("-trn-")).count();
            w.apply_orders(Faction::Red, &or);
            w.advance();
        }
        println!("{id}: 给运输队的命令 {n}，被拒 {bad}");
    }
}
