//! 与 Go 的 BenchmarkStepScaled 对应：每档规模取 150 个回合的平均单步耗时（局终自动重开）。
use project571_rs::engine::*;
use std::time::Instant;

fn run(n: i32, with_snapshot: bool) -> f64 {
    let mut w = World::new_scaled(GameMode::Eve, Doctrine::Spearhead, Doctrine::Dispersed, n);
    let mut total = std::time::Duration::ZERO;
    let mut done = 0;
    while done < 150 {
        if w.winner.is_some() {
            w = World::new_scaled(GameMode::Eve, Doctrine::Spearhead, Doctrine::Dispersed, n);
        }
        let t = Instant::now();
        if with_snapshot {
            std::hint::black_box(w.step());
        } else {
            w.advance();
        }
        total += t.elapsed();
        done += 1;
    }
    total.as_secs_f64() * 1000.0 / 150.0
}

fn main() {
    println!("{:>10} {:>16} {:>18}", "每方兵力", "step+快照 (ms)", "仅推进 advance (ms)");
    for n in [100, 250, 500, 1000, 2500] {
        println!("{:>10} {:>16.3} {:>18.3}", n, run(n, true), run(n, false));
    }
}
