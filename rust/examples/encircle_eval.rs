//! 新 AI「合围歼灭」对内置五个流派的战绩：双方各执蓝红，固定种子，引擎内直接对打（无网络延迟）。
//! 用法：cargo run --release --example encircle_eval -- [每方连数=100] [每组局数=10] [回合上限=1500]
use project571_rs::encircle::Encircle;
use project571_rs::engine::*;

fn play(enc_side: Faction, other: Doctrine, n: i32, seed: u64, max_ticks: i32) -> (Option<Faction>, i32, usize, usize) {
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Balanced, Doctrine::Balanced, n, 1000 + seed, 7 * seed + 3);
    w.ai_external = true;
    let mut ai = Encircle::new();
    while w.winner.is_none() && w.tick < max_ticks {
        let orders = ai.plan(&w, enc_side);
        let rej = w.apply_orders(enc_side, &orders);
        if !rej.is_empty() && w.tick < 3 {
            eprintln!("rejected: {:?}", &rej[..rej.len().min(3)]);
        }
        w.plan_ai_orders(enc_side.enemy(), other);
        w.advance();
    }
    let left = |f: Faction| w.units.iter().filter(|u| u.faction == f).count();
    (w.winner, w.tick, left(enc_side), left(enc_side.enemy()))
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: i32 = a.first().and_then(|s| s.parse().ok()).unwrap_or(100);
    let games: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(10);
    let max_ticks: i32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(1500);
    let t0 = std::time::Instant::now();
    let (mut tw, mut tg) = (0, 0);
    for d in Doctrine::ALL {
        let (mut win, mut draw, mut ticks, mut mine, mut theirs) = (0, 0, 0, 0, 0);
        for s in 0..games {
            for side in [Faction::Blue, Faction::Red] {
                let (wn, t, l1, l2) = play(side, d, n, s, max_ticks);
                match wn {
                    Some(f) if f == side => win += 1,
                    None => draw += 1,
                    _ => {}
                }
                ticks += t;
                mine += l1;
                theirs += l2;
            }
        }
        let g = games as i32 * 2;
        tw += win;
        tg += g;
        println!(
            "合围歼灭 vs {:<14} 胜 {:>2}/{}（平 {}） 平均 {:>4} 回合，结束时剩余 我 {:>4.0} / 敌 {:>4.0}",
            d.name(), win, g, draw, ticks / g, mine as f64 / g as f64, theirs as f64 / g as f64
        );
    }
    println!("总胜率 {:.0}%（{}/{}），用时 {:.1}s", 100.0 * tw as f64 / tg as f64, tw, tg, t0.elapsed().as_secs_f64());
}
