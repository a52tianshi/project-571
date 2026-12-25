//! 公平性检查：双方用同一流派、不同随机种子各打一局，统计蓝/红胜率。完全对称时应接近 50/50。
use project571_rs::engine::*;

fn main() {
    let n: i32 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(100);
    let games: u64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(40);
    for d in [Doctrine::Spearhead, Doctrine::Spearhead, Doctrine::Dispersed, Doctrine::Attrition, Doctrine::Counter] {
        let (mut blue, mut red, mut draw) = (0, 0, 0);
        for seed in 0..games {
            let mut w = World::new_scaled_seeded(GameMode::Eve, d, d, n, 1000 + seed, 7 * seed + 3);
            while w.winner.is_none() && w.tick < 600 {
                w.advance();
            }
            match w.winner {
                Some(Faction::Blue) => blue += 1,
                Some(Faction::Red) => red += 1,
                None => draw += 1,
            }
        }
        println!("{:>10?} 同流派 {} 局（每方 {} 连）：蓝胜 {:>2}  红胜 {:>2}  未分胜负 {}", d, games, n, blue, red, draw);
    }
}
