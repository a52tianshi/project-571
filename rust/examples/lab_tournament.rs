//! AI 擂台循环赛：每对 AI 各执蓝红打若干局（同一组种子，双方迷雾），多线程并行。
//! 用法：cargo run --release --example lab_tournament -- [--games 3] [--size 100] [--max-ticks 2688]
//!       [--players ai-claude,ai-gpt,ai-gemini,ai-hermes,encircle,spearhead,counter] [--focus ai-gpt]
//! --seed0 N：种子从 N 开始（调参用一批种子，验收换一批没见过的）。
//! --focus X：只打 X 参与的对局（自测用，快）。--no-variance：关掉伤害随机浮动（A/B 快筛用，每局只剩地图种子不同）。积分：胜 1、平 0.5、负 0。
//! 输出：积分榜、两两胜负矩阵、每个 AI 每回合出招的平均耗时（预算 20 ms）。
//! --first-to 4：抢四赛制。每对 AI 一轮打两局（主客场：各执一次蓝），一轮打完有一方赢满 4 局就结束，
//!   否则再打一轮；所以比分可能是 4-0、4-2、5-1、5-3、4-4 等。平局不算胜场。最多打 --max-rounds 轮（默认 8）。
//!   系列赛积分：赢 1、两边一样多胜场（含 4-4）0.5、输 0；另出系列赛积分榜和两两比分表。
use project571_rs::arena::{brain_by_id, fogged_world};
use project571_rs::engine::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

struct Game {
    blue: String,
    red: String,
    seed: u64,
}

struct Outcome {
    blue: String,
    red: String,
    winner: Option<Faction>,
    hq: bool,
    ticks: i32,
    left: (usize, usize),
    ms: (f64, f64), // 每回合平均出招耗时（蓝, 红）
    /// 组织度统计：溃退次数、投降连数、溃退那一刻的兵力之和、战损总数（双方合计）
    routs: i32,
    surrendered: i32,
    rout_strength: f64,
    lost: i32,
    /// 补给统计（每回合采样累计）：步兵、炮兵补给比例之和与样本数；补给低于一半的连·回合数；
    /// 运输队在途（有路线）的队·回合数与运输队·回合总数；被歼灭的运输队数
    sup: [(f64, u64); 2],
    low: (u64, u64),
    trn: (u64, u64),
    trn_lost: i32,
}

fn play(g: &Game, size: i32, max_ticks: i32, no_var: bool) -> Outcome {
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, size, 1000 + g.seed, 7 * g.seed + 3);
    w.disable_variance = no_var;
    w.ai_external = true;
    let mut b = brain_by_id(&g.blue).unwrap_or_else(|| panic!("未知 AI {}", g.blue));
    let mut r = brain_by_id(&g.red).unwrap_or_else(|| panic!("未知 AI {}", g.red));
    let (mut tb, mut tr) = (0.0, 0.0);
    let (mut sup, mut low, mut trn) = ([(0.0f64, 0u64); 2], (0u64, 0u64), (0u64, 0u64));
    while w.winner.is_none() && w.tick < max_ticks {
        let t0 = Instant::now();
        let ob = b.plan(&mut fogged_world(&w, Faction::Blue, 11 + g.seed), Faction::Blue);
        let t1 = Instant::now();
        let or = r.plan(&mut fogged_world(&w, Faction::Red, 29 + g.seed), Faction::Red);
        let t2 = Instant::now();
        tb += (t1 - t0).as_secs_f64();
        tr += (t2 - t1).as_secs_f64();
        w.apply_orders(Faction::Blue, &ob);
        w.apply_orders(Faction::Red, &or);
        w.advance();
        for u in &w.units {
            let max = tpl(u.kind).max_supply;
            match u.kind {
                UnitKind::Transport => {
                    trn.1 += 1;
                    if !u.path.is_empty() {
                        trn.0 += 1;
                    }
                }
                k => {
                    let r = u.supply / max;
                    let slot = match k {
                        UnitKind::Artillery => 1,
                        _ => 0,
                    };
                    if k != UnitKind::Cavalry {
                        sup[slot].0 += r;
                        sup[slot].1 += 1;
                    }
                    low.1 += 1;
                    if r < SUPPLY_FULL_ATTACK {
                        low.0 += 1;
                    }
                }
            }
        }
    }
    let n = w.tick.max(1) as f64;
    Outcome {
        blue: g.blue.clone(),
        red: g.red.clone(),
        winner: w.winner,
        hq: w.win_reason.contains("大本营"),
        ticks: w.tick,
        left: (w.units.iter().filter(|u| u.faction == Faction::Blue).count(), w.units.iter().filter(|u| u.faction == Faction::Red).count()),
        ms: (tb * 1000.0 / n, tr * 1000.0 / n),
        routs: w.routs[0] + w.routs[1],
        surrendered: w.surrendered[0] + w.surrendered[1],
        rout_strength: w.rout_strength_sum[0] + w.rout_strength_sum[1],
        lost: w.blue_lost + w.red_destroyed,
        sup,
        low,
        trn,
        trn_lost: w.transports_lost[0] + w.transports_lost[1],
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let games: u64 = get("--games").and_then(|v| v.parse().ok()).unwrap_or(3);
    let seed0: u64 = get("--seed0").and_then(|v| v.parse().ok()).unwrap_or(0);
    let size: i32 = get("--size").and_then(|v| v.parse().ok()).unwrap_or(100);
    let max_ticks: i32 = get("--max-ticks").and_then(|v| v.parse().ok()).unwrap_or(MATCH_MAX_TICKS);
    let players: Vec<String> = get("--players")
        .unwrap_or_else(|| "ai-claude,ai-gpt,ai-gemini,ai-hermes,encircle,spearhead,counter".into())
        .split(',')
        .map(|s| s.trim().to_string())
        .collect();
    let focus = get("--focus");
    let no_var = args.iter().any(|a| a == "--no-variance");
    let first_to: Option<usize> = get("--first-to").and_then(|v| v.parse().ok());
    let max_rounds: u64 = get("--max-rounds").and_then(|v| v.parse().ok()).unwrap_or(8);
    if let Some(n) = first_to {
        return series_main(seed0, &players, focus.as_deref(), n, max_rounds, size, max_ticks, no_var);
    }
    let mut queue = Vec::new();
    for (i, a) in players.iter().enumerate() {
        for b in players.iter().skip(i + 1) {
            if let Some(f) = &focus {
                if a != f && b != f {
                    continue;
                }
            }
            for s in 0..games {
                queue.push(Game { blue: a.clone(), red: b.clone(), seed: seed0 + s });
                queue.push(Game { blue: b.clone(), red: a.clone(), seed: seed0 + s });
            }
        }
    }
    let total = queue.len();
    eprintln!("{} 局（每对每边 {} 局，{} 档，上限 {} 回合）", total, games, size, max_ticks);
    let queue = Arc::new(Mutex::new(queue));
    let results = Arc::new(Mutex::new(Vec::new()));
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let start = Instant::now();
    let handles: Vec<_> = (0..threads)
        .map(|_| {
            let (q, res) = (queue.clone(), results.clone());
            std::thread::spawn(move || loop {
                let Some(g) = q.lock().unwrap().pop() else { break };
                let o = play(&g, size, max_ticks, no_var);
                let mut r = res.lock().unwrap();
                r.push(o);
                if r.len() % 10 == 0 {
                    eprintln!("  {}/{}", r.len(), total);
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let results = results.lock().unwrap();

    // 积分与矩阵
    let mut score: HashMap<&str, (f64, usize, usize, usize, usize)> = HashMap::new(); // 积分, 胜, 负, 平, 攻占大本营胜
    let mut cell: HashMap<(&str, &str), (usize, usize, usize)> = HashMap::new();
    let mut ms: HashMap<&str, (f64, usize)> = HashMap::new();
    let mut ticks = 0i64;
    for o in results.iter() {
        ticks += o.ticks as i64;
        for (me, foe, side, t) in [(&o.blue, &o.red, Faction::Blue, o.ms.0), (&o.red, &o.blue, Faction::Red, o.ms.1)] {
            let e = score.entry(me).or_default();
            let c = cell.entry((me, foe)).or_default();
            match o.winner {
                Some(x) if x == side => {
                    e.0 += 1.0;
                    e.1 += 1;
                    c.0 += 1;
                    if o.hq {
                        e.4 += 1;
                    }
                }
                None => {
                    e.0 += 0.5;
                    e.3 += 1;
                    c.2 += 1;
                }
                _ => {
                    e.2 += 1;
                    c.1 += 1;
                }
            }
            let m = ms.entry(me).or_default();
            m.0 += t;
            m.1 += 1;
        }
        let _ = o.left;
    }
    let mut rank: Vec<&str> = players.iter().map(|s| s.as_str()).filter(|p| score.contains_key(p)).collect();
    rank.sort_by(|a, b| {
        let (sa, sb) = (score[a], score[b]);
        let (ga, gb) = ((sa.1 + sa.2 + sa.3) as f64, (sb.1 + sb.2 + sb.3) as f64);
        (sb.0 / gb).partial_cmp(&(sa.0 / ga)).unwrap()
    });
    println!("\n积分榜（{} 档，{} 局，平均 {:.0} 回合，用时 {:.0} 秒）", size, total, ticks as f64 / total.max(1) as f64, start.elapsed().as_secs_f64());
    let games_n = results.len().max(1) as f64;
    let (routs, surr, rstr, lost) = results.iter().fold((0i64, 0i64, 0.0, 0i64), |a, o| (a.0 + o.routs as i64, a.1 + o.surrendered as i64, a.2 + o.rout_strength, a.3 + o.lost as i64));
    let hq_wins = results.iter().filter(|o| o.winner.is_some() && o.hq).count();
    let other_wins = results.iter().filter(|o| o.winner.is_some() && !o.hq).count();
    let draws = results.iter().filter(|o| o.winner.is_none()).count();
    println!("胜负方式：攻占大本营 {} / 其他（全歼） {} / 打满回合 {}", hq_wins, other_wins, draws);
    println!(
        "组织度：每局溃退 {:.1} 次、投降 {:.1} 连（占战损 {:.0}%），溃退时平均兵力 {:.1}",
        routs as f64 / games_n,
        surr as f64 / games_n,
        100.0 * surr as f64 / lost.max(1) as f64,
        rstr / routs.max(1) as f64
    );
    let mut sup = [(0.0f64, 0u64); 2];
    let (mut low, mut trn, mut trn_lost) = ((0u64, 0u64), (0u64, 0u64), 0i64);
    for o in results.iter() {
        for k in 0..2 {
            sup[k].0 += o.sup[k].0;
            sup[k].1 += o.sup[k].1;
        }
        low = (low.0 + o.low.0, low.1 + o.low.1);
        trn = (trn.0 + o.trn.0, trn.1 + o.trn.1);
        trn_lost += o.trn_lost as i64;
    }
    println!(
        "补给：平均补给比例 步兵 {:.0}% / 炮兵 {:.0}%，补给低于一半的连·回合 {:.1}%，运输队在途 {:.0}%，每局被歼灭运输队 {:.1}",
        100.0 * sup[0].0 / sup[0].1.max(1) as f64,
        100.0 * sup[1].0 / sup[1].1.max(1) as f64,
        100.0 * low.0 as f64 / low.1.max(1) as f64,
        100.0 * trn.0 as f64 / trn.1.max(1) as f64,
        trn_lost as f64 / games_n
    );
    println!("| 名次 | AI | 得分率 | 胜 | 负 | 平 | 其中攻占大本营 | 出招耗时 ms/回合 |");
    println!("|---:|---|---:|---:|---:|---:|---:|---:|");
    for (k, p) in rank.iter().enumerate() {
        let s = score[p];
        let g = (s.1 + s.2 + s.3) as f64;
        let m = ms[p];
        println!("| {} | {} | {:.0}% | {} | {} | {} | {} | {:.2} |", k + 1, p, 100.0 * s.0 / g, s.1, s.2, s.3, s.4, m.0 / m.1 as f64);
    }
    println!("\n两两战绩（行对列：胜-负-平）");
    print!("| |");
    for p in &rank {
        print!(" {} |", p);
    }
    println!();
    print!("|---|");
    for _ in &rank {
        print!("---|");
    }
    println!();
    for a in &rank {
        print!("| {} |", a);
        for b in &rank {
            match cell.get(&(*a, *b)) {
                Some(c) if a != b => print!(" {}-{}-{} |", c.0, c.1, c.2),
                _ => print!(" · |"),
            }
        }
        println!();
    }
}

/// 抢 N 赛制：每对一轮主客场两局，打完一轮有人满 N 胜就停（最多 max_rounds 轮）。
fn series_main(seed0: u64, players: &[String], focus: Option<&str>, first_to: usize, max_rounds: u64, size: i32, max_ticks: i32, no_var: bool) {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for (i, a) in players.iter().enumerate() {
        for b in players.iter().skip(i + 1) {
            if focus.is_some_and(|f| a != f && b != f) {
                continue;
            }
            pairs.push((a.clone(), b.clone()));
        }
    }
    eprintln!("{} 对，抢 {} 赛制（一轮主客场两局，最多 {} 轮），{} 档，上限 {} 回合", pairs.len(), first_to, max_rounds, size, max_ticks);
    let total = pairs.len();
    let queue = Arc::new(Mutex::new(pairs));
    // 每对：(a, b, a 胜, b 胜, 平, 局数)
    let series: Arc<Mutex<Vec<(String, String, usize, usize, usize, usize)>>> = Arc::new(Mutex::new(Vec::new()));
    let games: Arc<Mutex<Vec<Outcome>>> = Arc::new(Mutex::new(Vec::new()));
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let start = Instant::now();
    let handles: Vec<_> = (0..threads)
        .map(|_| {
            let (q, sr, gr) = (queue.clone(), series.clone(), games.clone());
            std::thread::spawn(move || loop {
                let Some((a, b)) = q.lock().unwrap().pop() else { break };
                let (mut wa, mut wb, mut dr, mut n) = (0usize, 0usize, 0usize, 0usize);
                for round in 0..max_rounds {
                    for (blue, red) in [(&a, &b), (&b, &a)] {
                        let o = play(&Game { blue: blue.clone(), red: red.clone(), seed: seed0 + round }, size, max_ticks, no_var);
                        n += 1;
                        match o.winner {
                            Some(Faction::Blue) if blue == &a => wa += 1,
                            Some(Faction::Red) if red == &a => wa += 1,
                            Some(_) => wb += 1,
                            None => dr += 1,
                        }
                        gr.lock().unwrap().push(o);
                    }
                    if wa >= first_to || wb >= first_to {
                        break;
                    }
                }
                let mut s = sr.lock().unwrap();
                s.push((a.clone(), b.clone(), wa, wb, dr, n));
                eprintln!("  {}/{} {} {}-{} {}", s.len(), total, a, wa, wb, b);
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let series = series.lock().unwrap();
    let games = games.lock().unwrap();
    // 系列赛积分榜
    let mut pts: HashMap<&str, (f64, usize, usize, usize, usize, usize)> = HashMap::new(); // 积分, 系列胜, 系列负, 系列平, 局胜, 局负
    for (a, b, wa, wb, _, _) in series.iter() {
        let (ra, rb) = if wa > wb { (1.0, 0.0) } else if wb > wa { (0.0, 1.0) } else { (0.5, 0.5) };
        for (me, r, w, l) in [(a.as_str(), ra, *wa, *wb), (b.as_str(), rb, *wb, *wa)] {
            let e = pts.entry(me).or_default();
            e.0 += r;
            if r == 1.0 {
                e.1 += 1;
            } else if r == 0.0 {
                e.2 += 1;
            } else {
                e.3 += 1;
            }
            e.4 += w;
            e.5 += l;
        }
    }
    let mut rank: Vec<&str> = players.iter().map(|s| s.as_str()).filter(|p| pts.contains_key(p)).collect();
    rank.sort_by(|x, y| {
        let (a, b) = (pts[x], pts[y]);
        b.0.partial_cmp(&a.0).unwrap().then((b.4 as i64 - b.5 as i64).cmp(&(a.4 as i64 - a.5 as i64)))
    });
    let avg_ticks = games.iter().map(|o| o.ticks as f64).sum::<f64>() / games.len().max(1) as f64;
    println!("\n系列赛积分榜（抢 {} 赛制，{} 档，{} 对、共 {} 局，平均 {:.0} 回合，用时 {:.0} 秒）", first_to, size, series.len(), games.len(), avg_ticks, start.elapsed().as_secs_f64());
    println!("| 名次 | AI | 系列赛积分 | 系列 胜-负-平 | 局 胜-负 |");
    println!("|---:|---|---:|---:|---:|");
    for (k, p) in rank.iter().enumerate() {
        let e = pts[p];
        println!("| {} | {} | {} | {}-{}-{} | {}-{} |", k + 1, p, e.0, e.1, e.2, e.3, e.4, e.5);
    }
    println!("\n两两比分（行对列，胜场-胜场；括号里是平局数）");
    print!("| |");
    for p in &rank {
        print!(" {} |", p);
    }
    println!();
    print!("|---|");
    for _ in &rank {
        print!("---|");
    }
    println!();
    for x in &rank {
        print!("| {} |", x);
        for y in &rank {
            if x == y {
                print!(" · |");
                continue;
            }
            let cell = series.iter().find_map(|(a, b, wa, wb, d, _)| {
                if a == x && b == y {
                    Some((*wa, *wb, *d))
                } else if a == y && b == x {
                    Some((*wb, *wa, *d))
                } else {
                    None
                }
            });
            match cell {
                Some((w, l, 0)) => print!(" {w}-{l} |"),
                Some((w, l, d)) => print!(" {w}-{l}（平{d}）|"),
                None => print!(" |"),
            }
        }
        println!();
    }
}
