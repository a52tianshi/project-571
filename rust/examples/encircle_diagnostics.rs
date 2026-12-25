//! 独立种子段和规划耗时诊断。参数同 encircle_eval，随后可传起始种子和对手 ID。
use project571_rs::arena::{fogged_world, plan_doctrine};
use project571_rs::encircle::Encircle;
use project571_rs::engine::*;

fn play(
    enc_side: Faction,
    other: Doctrine,
    n: i32,
    seed: u64,
    max_ticks: i32,
) -> (Option<Faction>, i32, usize, usize, Vec<std::time::Duration>) {
    let mut w = World::new_scaled_seeded(
        GameMode::Ext,
        Doctrine::Spearhead,
        Doctrine::Spearhead,
        n,
        1000 + seed,
        7 * seed + 3,
    );
    w.ai_external = true;
    let mut ai = Encircle::new();
    let mut times = Vec::new();
    while w.winner.is_none() && w.tick < max_ticks {
        let start = std::time::Instant::now();
        let orders = ai.plan(&fogged_world(&w, enc_side, 11), enc_side);
        times.push(start.elapsed());
        let rej = w.apply_orders(enc_side, &orders);
        if !rej.is_empty() && w.tick < 3 {
            eprintln!("rejected: {:?}", &rej[..rej.len().min(3)]);
        }
        { let mut fw = fogged_world(&w, enc_side.enemy(), 29); let o = plan_doctrine(&mut fw, enc_side.enemy(), other); w.apply_orders(enc_side.enemy(), &o); }
        w.advance();
    }
    let left = |f: Faction| w.units.iter().filter(|u| u.faction == f).count();
    (
        w.winner,
        w.tick,
        left(enc_side),
        left(enc_side.enemy()),
        times,
    )
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: i32 = a.first().and_then(|s| s.parse().ok()).unwrap_or(100);
    let games: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(10);
    let max_ticks: i32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(1500);
    let first_seed = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
    let opponent = a
        .get(4)
        .map(|id| Doctrine::parse(id).expect("unknown opponent"));
    let mut times = Vec::new();
    let t0 = std::time::Instant::now();
    let (mut tw, mut tg) = (0, 0);
    for d in Doctrine::ALL {
        if opponent.is_some_and(|picked| d != picked) {
            continue;
        }
        let (mut win, mut draw, mut ticks, mut mine, mut theirs) = (0, 0, 0, 0, 0);
        for s in first_seed..first_seed + games {
            for side in [Faction::Blue, Faction::Red] {
                let (wn, t, l1, l2, samples) = play(side, d, n, s, max_ticks);
                times.extend(samples);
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
            d.name(),
            win,
            g,
            draw,
            ticks / g,
            mine as f64 / g as f64,
            theirs as f64 / g as f64
        );
    }
    times.sort_unstable();
    if let Some(max) = times.last() {
        let ms = |p: usize| times[(times.len() - 1) * p / 100].as_secs_f64() * 1000.0;
        println!(
            "规划 {} 回合，P50 {:.2} ms，P95 {:.2} ms，P99 {:.2} ms，最大 {:.2} ms",
            times.len(),
            ms(50),
            ms(95),
            ms(99),
            max.as_secs_f64() * 1000.0
        );
    }
    println!(
        "总胜率 {:.0}%（{}/{}），用时 {:.1}s",
        100.0 * tw as f64 / tg as f64,
        tw,
        tg,
        t0.elapsed().as_secs_f64()
    );
}
