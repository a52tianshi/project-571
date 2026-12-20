//! 计时：跑一局指定规模的 AI 对战，打印回合数、耗时与胜方。
use project571_rs::engine::*;
fn main() {
    let n: i32 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(1000);
    let t0 = std::time::Instant::now();
    let mut w = World::new_scaled_seeded(GameMode::Eve, Doctrine::Spearhead, Doctrine::Counter, n, 1, 2);
    while w.winner.is_none() && w.tick < 2000 { w.advance(); }
    println!("每方 {} 连 {}×{}：{} 回合，耗时 {:.1}s，胜方 {:?}，剩余 蓝{} 红{}", n, w.cols, w.rows, w.tick, t0.elapsed().as_secs_f64(), w.winner,
        w.units.iter().filter(|u| u.faction == Faction::Blue).count(), w.units.iter().filter(|u| u.faction == Faction::Red).count());
}
