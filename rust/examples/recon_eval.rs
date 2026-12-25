//! 新 AI「侦察集中」对内置五个流派和「合围歼灭」的战绩（双方都在迷雾下，各执蓝红，固定种子）。
//! 用法：cargo run --release --example recon_eval -- [每方连数=100] [每组局数=10] [回合上限=1500] [v]
//! 加第四个参数 v 打印每局侦察 / 集中 / 开打的时间点与集中点。
use project571_rs::arena::{fogged_world, plan_doctrine};
use project571_rs::encircle::Encircle;
use project571_rs::engine::*;
use project571_rs::recon::Recon;

#[derive(Clone, Copy)]
enum Foe {
    Doctrine(Doctrine),
    Encircle,
}

fn play(side: Faction, foe: Foe, n: i32, seed: u64, max_ticks: i32, verbose: bool) -> (Option<Faction>, i32, usize, usize, bool) {
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, n, 1000 + seed, 7 * seed + 3);
    w.ai_external = true;
    let mut ai = Recon::new();
    let mut enc = Encircle::new();
    let mut last = "scout";
    while w.winner.is_none() && w.tick < max_ticks {
        let orders = ai.plan(&fogged_world(&w, side, 11), side);
        let rej = w.apply_orders(side, &orders);
        if !rej.is_empty() && w.tick < 3 {
            eprintln!("rejected: {:?}", &rej[..rej.len().min(3)]);
        }
        if verbose && ai.phase() != last {
            last = ai.phase();
            println!("    T{} → {} 集中点 {:?}", w.tick, last, ai.sector_row());
        }
        let mut fw = fogged_world(&w, side.enemy(), 29);
        let o = match foe {
            Foe::Doctrine(d) => plan_doctrine(&mut fw, side.enemy(), d),
            Foe::Encircle => enc.plan(&fw, side.enemy()),
        };
        w.apply_orders(side.enemy(), &o);
        w.advance();
    }
    let left = |f: Faction| w.units.iter().filter(|u| u.faction == f).count();
    (w.winner, w.tick, left(side), left(side.enemy()), w.win_reason.contains("大本营"))
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: i32 = a.first().and_then(|s| s.parse().ok()).unwrap_or(100);
    let games: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(10);
    let max_ticks: i32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(1500);
    let verbose = a.get(3).is_some();
    let t0 = std::time::Instant::now();
    let mut foes: Vec<(Foe, &str)> = Doctrine::ALL.iter().map(|&d| (Foe::Doctrine(d), d.name())).collect();
    foes.push((Foe::Encircle, "合围歼灭"));
    let (mut tw, mut tg) = (0, 0);
    for (foe, name) in foes {
        let (mut win, mut draw, mut ticks, mut mine, mut theirs, mut hq_win, mut hq_loss) = (0, 0, 0, 0, 0, 0, 0);
        for s in 0..games {
            for side in [Faction::Blue, Faction::Red] {
                let (wn, t, l1, l2, by_hq) = play(side, foe, n, s, max_ticks, verbose);
                if verbose {
                    println!("  {name} 第{s}局 {side:?} T{t} 胜方 {wn:?} 剩 我{l1} 敌{l2}{}", if by_hq { " 大本营" } else { "" });
                }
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
            "侦察集中 vs {:<14} 胜 {:>2}/{}（平 {}，攻占大本营胜 {}，被偷家 {}） 平均 {:>4} 回合，结束时剩余 我 {:>4.0} / 敌 {:>4.0}",
            name, win, g, draw, hq_win, hq_loss, ticks / g, mine as f64 / g as f64, theirs as f64 / g as f64
        );
    }
    println!("总胜率 {:.0}%（{}/{}），用时 {:.1}s", 100.0 * tw as f64 / tg as f64, tw, tg, t0.elapsed().as_secs_f64());
}
