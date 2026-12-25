//! 致命度体检：每个连从第一次受伤到覆没经历了多少回合（1 回合≈5 分钟），以及“一回合内从高兵力直接被打没”的比例。
use project571_rs::engine::*;
use std::collections::HashMap;

fn main() {
    let games: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(40);
    let mut lifetimes: Vec<i32> = Vec::new();
    let mut one_shot_from_high = 0u64;
    let mut deaths = 0u64;
    let mut per_tick_loss: Vec<f64> = Vec::new();
    for seed in 0..games {
        let mut w = World::new_scaled_seeded(GameMode::Eve, Doctrine::Spearhead, Doctrine::Spearhead, 100, 500 + seed, 17 * seed + 1);
        let mut first_hit: HashMap<String, i32> = HashMap::new();
        let mut last: HashMap<String, f64> = w.units.iter().map(|u| (u.id.clone(), u.strength)).collect();
        while w.winner.is_none() && w.tick < 800 {
            w.advance();
            let now: HashMap<String, f64> = w.units.iter().map(|u| (u.id.clone(), u.strength)).collect();
            for (id, prev) in last.iter() {
                let cur = *now.get(id).unwrap_or(&0.0);
                if cur < *prev {
                    first_hit.entry(id.clone()).or_insert(w.tick);
                    if id.contains("inf") { per_tick_loss.push(prev - cur); }
                }
                if cur <= 0.0 && *prev > 0.0 && id.contains("inf") {
                    deaths += 1;
                    lifetimes.push(w.tick - first_hit[id] + 1);
                    if *prev >= 80.0 { one_shot_from_high += 1; }
                }
            }
            last = now.into_iter().filter(|(_, s)| *s > 0.0).collect();
        }
    }
    lifetimes.sort();
    per_tick_loss.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |v: &Vec<i32>, p: f64| v[((v.len() as f64 - 1.0) * p) as usize];
    let pctf = |v: &Vec<f64>, p: f64| v[((v.len() as f64 - 1.0) * p) as usize];
    println!("步兵连覆没 {} 次（{} 局，均衡 vs 均衡，每方 100 连）", deaths, games);
    println!("从第一次受伤到覆没：中位数 {} 回合（≈{} 分钟），25% 分位 {} 回合，75% 分位 {} 回合",
        pct(&lifetimes, 0.5), pct(&lifetimes, 0.5) * 5, pct(&lifetimes, 0.25), pct(&lifetimes, 0.75));
    println!("一回合内从 ≥80 兵力直接被打没：{:.0}% 的覆没", 100.0 * one_shot_from_high as f64 / deaths as f64);
    println!("步兵每次受伤的单回合损失：中位数 {:.1}，90% 分位 {:.1}，99% 分位 {:.1}，最大 {:.1}",
        pctf(&per_tick_loss, 0.5), pctf(&per_tick_loss, 0.9), pctf(&per_tick_loss, 0.99), per_tick_loss.last().unwrap());
}
