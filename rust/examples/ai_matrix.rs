//! 任意自带 AI 两两对打（双方都在迷雾下，各执蓝红，固定种子），打印胜率矩阵。用来给难度分档。
//! 用法：cargo run --release --example ai_matrix -- [每方连数=100] [每组局数=4] [AI id ...]
use project571_rs::arena::{brain_by_id, builtin_ais, fogged_world};
use project571_rs::engine::*;

fn play(a: &str, b: &str, a_side: Faction, n: i32, seed: u64) -> Option<bool> {
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, n, 1000 + seed, 7 * seed + 3);
    w.ai_external = true;
    let (mut ba, mut bb) = (brain_by_id(a).unwrap(), brain_by_id(b).unwrap());
    while w.winner.is_none() && w.tick < 1500 {
        let oa = ba.plan(&mut fogged_world(&w, a_side, 11), a_side);
        let ob = bb.plan(&mut fogged_world(&w, a_side.enemy(), 29), a_side.enemy());
        w.apply_orders(a_side, &oa);
        w.apply_orders(a_side.enemy(), &ob);
        w.advance();
    }
    w.winner.map(|f| f == a_side)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: i32 = a.first().and_then(|s| s.parse().ok()).unwrap_or(100);
    let games: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(4);
    let ids: Vec<String> = if a.len() > 2 { a[2..].to_vec() } else { builtin_ais().iter().map(|(i, _)| i.to_string()).collect() };
    print!("{:>10}", "");
    for b in &ids { print!("{:>10}", b); }
    println!("   总胜率");
    for x in &ids {
        print!("{:>10}", x);
        let (mut tw, mut tg) = (0, 0);
        for y in &ids {
            if x == y { print!("{:>10}", "-"); continue; }
            let mut wins = 0.0;
            for s in 0..games {
                for side in [Faction::Blue, Faction::Red] {
                    wins += match play(x, y, side, n, s) { Some(true) => 1.0, None => 0.5, _ => 0.0 };
                }
            }
            let g = games as f64 * 2.0;
            tw += wins as i32; tg += g as i32;
            print!("{:>10}", format!("{:.0}%", 100.0 * wins / g));
        }
        println!("   {:.0}%", 100.0 * tw as f64 / tg.max(1) as f64);
    }
}
