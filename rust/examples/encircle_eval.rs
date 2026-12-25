//! 新 AI「合围歼灭」对内置五个流派的战绩：双方各执蓝红，固定种子，引擎内直接对打（无网络延迟）；
//! 双方都在战争迷雾下决策（与真实对局中指挥官看到的局面一致）。
//! 用法：cargo run --release --example encircle_eval -- [每方连数=100] [每组局数=10] [回合上限=1500]
use project571_rs::arena::{fogged_world, plan_doctrine};
use project571_rs::encircle::Encircle;
use project571_rs::engine::*;

fn play(enc_side: Faction, other: Doctrine, n: i32, seed: u64, max_ticks: i32) -> (Option<Faction>, i32, usize, usize, bool) {
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, n, 1000 + seed, 7 * seed + 3);
    w.ai_external = true;
    let mut ai = Encircle::new();
    while w.winner.is_none() && w.tick < max_ticks {
        let orders = ai.plan(&fogged_world(&w, enc_side, 11), enc_side);
        let rej = w.apply_orders(enc_side, &orders);
        if !rej.is_empty() && w.tick < 3 {
            eprintln!("rejected: {:?}", &rej[..rej.len().min(3)]);
        }
        { let mut fw = fogged_world(&w, enc_side.enemy(), 29); let o = plan_doctrine(&mut fw, enc_side.enemy(), other); w.apply_orders(enc_side.enemy(), &o); }
        w.advance();
    }
    let left = |f: Faction| w.units.iter().filter(|u| u.faction == f).count();
    (w.winner, w.tick, left(enc_side), left(enc_side.enemy()), w.win_reason.contains("大本营"))
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: i32 = a.first().and_then(|s| s.parse().ok()).unwrap_or(100);
    let games: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(10);
    let max_ticks: i32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(1500);
    let t0 = std::time::Instant::now();
    let (mut tw, mut tg) = (0, 0);
    for d in Doctrine::ALL {
        let (mut win, mut draw, mut ticks, mut mine, mut theirs, mut hq_win, mut hq_loss) = (0, 0, 0, 0, 0, 0, 0);
        for s in 0..games {
            for side in [Faction::Blue, Faction::Red] {
                let (wn, t, l1, l2, by_hq) = play(side, d, n, s, max_ticks);
                match wn {
                    Some(f) if f == side => {
                        win += 1;
                        hq_win += by_hq as i32;
                    }
                    None => draw += 1,
                    _ => hq_loss += by_hq as i32,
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
            "合围歼灭 vs {:<14} 胜 {:>2}/{}（平 {}，攻占大本营胜 {}，被偷家 {}） 平均 {:>4} 回合，结束时剩余 我 {:>4.0} / 敌 {:>4.0}",
            d.name(), win, g, draw, hq_win, hq_loss, ticks / g, mine as f64 / g as f64, theirs as f64 / g as f64
        );
    }
    println!("总胜率 {:.0}%（{}/{}），用时 {:.1}s", 100.0 * tw as f64 / tg as f64, tw, tg, t0.elapsed().as_secs_f64());
}
