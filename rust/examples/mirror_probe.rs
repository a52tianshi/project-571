//! 同一个 AI 红蓝对打：看蓝红公平、歼灭来源（分白天 / 夜晚）、被拒命令；还能让一方少几个某兵种，看这个兵种有多重要。
//! 用法：cargo run --release --example mirror_probe -- [--games 每个 AI 的局数，默认 36] [--players a,b] [--seed0 N] [--cut art:4]
//! 给了 --cut 时，少兵的一方蓝红轮流当，输出少兵方得分率（50% = 没影响）。
use project571_rs::arena::{brain_by_id, fogged_world};
use project571_rs::engine::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

#[derive(Default)]
struct Sum {
    games: usize,
    blue: f64,
    cut: f64,
    draws: usize,
    ticks: i64,
    /// [白天, 夜晚][炮击, 直射, 近战] 歼灭的连数
    kills: [[i64; 3]; 2],
    surrendered: i64,
    lost: i64,
    blind: usize,
    engine: f64,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let games: usize = get("--games").and_then(|v| v.parse().ok()).unwrap_or(36);
    let seed0: u64 = get("--seed0").and_then(|v| v.parse().ok()).unwrap_or(0);
    let players: Vec<String> = get("--players").unwrap_or_else(|| "ai-指挥链,ai-炮台,ai-gemini,ai-gpt,ai-claude,ai-hermes,encircle,recon,counter,spearhead,dispersed,attrition".into()).split(',').map(String::from).collect();
    let hills = args.iter().any(|a| a == "--hills");
    let cut = get("--cut").map(|c| {
        let (k, n) = c.split_once(':').expect("--cut art:4");
        let kind = match k { "inf" => UnitKind::Infantry, "art" => UnitKind::Artillery, "cav" => UnitKind::Cavalry, _ => UnitKind::Transport };
        (kind, n.parse::<usize>().unwrap())
    });
    let jobs: Vec<(usize, u64)> = (0..games as u64).flat_map(|s| (0..players.len()).map(move |p| (p, s))).collect();
    let (next, total) = (AtomicUsize::new(0), Mutex::new(Sum::default()));
    std::thread::scope(|sc| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            sc.spawn(|| {
                while let Some(&(p, s)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let seed = seed0 + s;
                    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1000 + seed, 7 * seed + 3);
                    w.ai_external = true;
                    if hills {
                        w.raise_hills(seed);
                    }
                    let weak = if (s + p as u64) % 2 == 0 { Faction::Blue } else { Faction::Red };
                    if let Some((kind, n)) = cut {
                        let mut left = n;
                        w.units.retain(|u| {
                            let drop = left > 0 && u.faction == weak && u.kind == kind;
                            left -= usize::from(drop);
                            !drop
                        });
                    }
                    let (mut b, mut r) = (brain_by_id(&players[p]).unwrap(), brain_by_id(&players[p]).unwrap());
                    let mut one = Sum { games: 1, ..Default::default() };
                    while w.winner.is_none() && w.tick < MATCH_MAX_TICKS {
                        let ob = b.plan(&mut fogged_world(&w, Faction::Blue, 11 + seed), Faction::Blue);
                        let or = r.plan(&mut fogged_world(&w, Faction::Red, 29 + seed), Faction::Red);
                        for x in w.apply_orders(Faction::Blue, &ob).iter().chain(&w.apply_orders(Faction::Red, &or)) {
                            one.blind += usize::from(x.contains("看不见"));
                        }
                        let t = std::time::Instant::now();
                        w.advance();
                        one.engine += t.elapsed().as_secs_f64();
                        let hour = (6 * 3600 + w.tick * SECONDS_PER_TICK) / 3600 % 24;
                        let night = usize::from(!(6..20).contains(&hour));
                        for e in &w.events {
                            let k = if e.kind == "melee" { 2 } else if e.summary.contains("火力") { 1 } else { 0 };
                            one.kills[night][k] += e.destroyed as i64;
                        }
                    }
                    one.ticks = w.tick as i64;
                    one.surrendered = (w.surrendered[0] + w.surrendered[1]) as i64;
                    one.lost = (w.blue_lost + w.red_destroyed) as i64;
                    let pts = |f: Faction| match w.winner { None => 0.5, Some(x) => f64::from(x == f) };
                    one.blue = pts(Faction::Blue);
                    one.cut = pts(weak);
                    one.draws = usize::from(w.winner.is_none());
                    let mut t = total.lock().unwrap();
                    t.games += 1; t.blue += one.blue; t.cut += one.cut; t.draws += one.draws; t.ticks += one.ticks;
                    t.surrendered += one.surrendered; t.lost += one.lost; t.blind += one.blind; t.engine += one.engine;
                    for n in 0..2 { for k in 0..3 { t.kills[n][k] += one.kills[n][k]; } }
                }
            });
        }
    });
    let t = total.into_inner().unwrap();
    let g = t.games as f64;
    println!("{} 局：平均 {:.0} 回合，平局 {}，蓝方得分率 {:.1}%（±{:.1}）", t.games, t.ticks as f64 / g, t.draws, 100.0 * t.blue / g, 100.0 / g.sqrt());
    if cut.is_some() { println!("少兵方得分率 {:.1}%", 100.0 * t.cut / g); }
    for (n, name) in ["白天", "夜晚"].iter().enumerate() {
        let s = t.kills[n].iter().sum::<i64>().max(1) as f64;
        println!("{name}：直接歼灭 每局 {:.1} 连，炮击 {:.0}% / 直射 {:.0}% / 近战 {:.0}%", s / g, 100.0 * t.kills[n][0] as f64 / s, 100.0 * t.kills[n][1] as f64 / s, 100.0 * t.kills[n][2] as f64 / s);
    }
    println!("投降占战损 {:.0}%，炮击看不见被拒 每局 {:.1} 条，引擎每回合 {:.3} ms", 100.0 * t.surrendered as f64 / t.lost.max(1) as f64, t.blind as f64 / g, 1000.0 * t.engine / t.ticks as f64);
}
