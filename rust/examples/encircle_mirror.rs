//! 合围歼灭自己打自己（双方都在迷雾下），打印偷袭小队与大本营守军的动向。
//! 用法：cargo run --release --example encircle_mirror -- [每方连数=100] [局数=6]
use project571_rs::arena::fogged_world;
use project571_rs::encircle::Encircle;
use project571_rs::engine::*;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: i32 = a.first().and_then(|s| s.parse().ok()).unwrap_or(100);
    let games: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(6);
    let verbose = a.get(2).is_some();
    let (mut bw, mut rw, mut hq) = (0, 0, 0);
    for s in 0..games {
        let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, n, 1000 + s, 7 * s + 3);
        w.ai_external = true;
        let (mut blue, mut red) = (Encircle::new(), Encircle::new());
        while w.winner.is_none() && w.tick < 1500 {
            let ob = blue.plan(&fogged_world(&w, Faction::Blue, 11), Faction::Blue);
            let or = red.plan(&fogged_world(&w, Faction::Red, 29), Faction::Red);
            w.apply_orders(Faction::Blue, &ob);
            w.apply_orders(Faction::Red, &or);
            w.advance();
            if verbose && w.tick % 20 == 0 {
                for (f, ai) in [(Faction::Blue, &blue), (Faction::Red, &red)] {
                    let pos: Vec<String> = ai.raiders().iter().filter_map(|id| w.units.iter().find(|u| &u.id == id)).map(|u| { let (c, r) = axial_to_offset(u.pos); format!("({c},{r}){:.0}", u.strength) }).collect();
                    println!("T{} {:?} 偷袭 {}", w.tick, f, pos.join(" "));
                }
            }
        }
        let left = |f: Faction| w.units.iter().filter(|u| u.faction == f).count();
        match w.winner { Some(Faction::Blue) => bw += 1, Some(Faction::Red) => rw += 1, None => {} }
        hq += w.win_reason.contains("大本营") as i32;
        println!("第{}局 T{} 胜方 {:?} 剩余 蓝{} 红{} {}", s, w.tick, w.winner, left(Faction::Blue), left(Faction::Red), w.win_reason);
    }
    println!("蓝胜 {bw} 红胜 {rw}，其中攻占大本营 {hq}");
}
