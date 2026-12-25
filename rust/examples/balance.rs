//! 数值体检：统计对局时长、击杀来源（炮击 / 步兵火力 / 近战）、伤害来源、兵种存活、堆叠程度，以及流派克制矩阵。
use project571_rs::engine::*;

const DOCS: [Doctrine; 5] = [Doctrine::Spearhead, Doctrine::Spearhead, Doctrine::Dispersed, Doctrine::Attrition, Doctrine::Counter];

#[derive(Default)]
struct Agg {
    games: u64,
    ticks: u64,
    first_contact: u64,
    kills_art: u64,
    kills_fire: u64,
    kills_melee: u64,
    dmg_art: f64,
    dmg_fire: f64,
    dmg_melee: f64,
    win_left_frac: f64,
    win_art_left: f64,
    win_inf_left: f64,
    stack_sum: f64,
    stack_samples: u64,
    max_stack: usize,
}

fn dmg_of(summary: &str, key: &str) -> f64 {
    summary.split(key).nth(1).and_then(|r| r.trim_start().split(|c: char| !c.is_ascii_digit() && c != '.').next()).and_then(|s| s.parse().ok()).unwrap_or(0.0)
}

fn play(b: Doctrine, r: Doctrine, n: i32, seed: u64, agg: &mut Agg) -> Option<Faction> {
    let mut w = World::new_scaled_seeded(GameMode::Eve, b, r, n, 9000 + seed, 31 * seed + 5);
    let mut contact = 0;
    while w.winner.is_none() && w.tick < 800 {
        w.advance();
        for e in &w.events {
            if contact == 0 {
                contact = w.tick;
            }
            let fire = e.summary.contains("火力");
            match (e.kind, fire) {
                ("ranged", true) => { agg.kills_fire += e.destroyed as u64; agg.dmg_fire += dmg_of(&e.summary, "杀伤"); }
                ("ranged", false) => { agg.kills_art += e.destroyed as u64; agg.dmg_art += dmg_of(&e.summary, "杀伤"); }
                _ => { agg.kills_melee += e.destroyed as u64; agg.dmg_melee += dmg_of(&e.summary, "杀伤") + dmg_of(&e.summary, "反击"); }
            }
        }
        if w.tick % 10 == 0 {
            let mut cells = std::collections::HashMap::new();
            for u in &w.units { *cells.entry((u.pos.q, u.pos.r)).or_insert(0usize) += 1; }
            for (_, c) in cells { agg.stack_sum += c as f64; agg.stack_samples += 1; agg.max_stack = agg.max_stack.max(c); }
        }
    }
    agg.games += 1;
    agg.ticks += w.tick as u64;
    agg.first_contact += contact as u64;
    // 注意：击杀里近战“突破夺格”事件不带伤害数字，近战伤害只统计未清空阵地的交战
    if let Some(win) = w.winner {
        let left: Vec<&Unit> = w.units.iter().filter(|u| u.faction == win).collect();
        agg.win_left_frac += left.len() as f64 / n as f64;
        let art_total = (n / 5) as f64;
        agg.win_art_left += left.iter().filter(|u| u.kind == UnitKind::Artillery).count() as f64 / art_total;
        agg.win_inf_left += left.iter().filter(|u| u.kind == UnitKind::Infantry).count() as f64 / (n as f64 - art_total);
    }
    w.winner
}

fn main() {
    let n: i32 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(100);
    let games: u64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(30);
    let mut agg = Agg::default();
    println!("流派克制（行=流派A 对 列=流派B，A 的胜率；双方各执蓝红各 {} 局）", games);
    print!("{:>10}", "");
    for d in DOCS { print!("{:>11?}", d); }
    println!();
    for a in DOCS {
        print!("{:>10?}", a);
        for b in DOCS {
            let mut a_wins = 0;
            for s in 0..games {
                if play(a, b, n, s, &mut agg) == Some(Faction::Blue) { a_wins += 1; }
                if play(b, a, n, 1000 + s, &mut agg) == Some(Faction::Red) { a_wins += 1; }
            }
            print!("{:>10.0}%", 100.0 * a_wins as f64 / (2 * games) as f64);
        }
        println!();
    }
    let g = agg.games as f64;
    let kills = (agg.kills_art + agg.kills_fire + agg.kills_melee) as f64;
    let dmg = agg.dmg_art + agg.dmg_fire + agg.dmg_melee;
    println!("\n共 {} 局（每方 {} 连）", agg.games, n);
    println!("平均对局 {:.0} 回合（≈ {:.1} 小时战场时间），首次交火在第 {:.0} 回合", agg.ticks as f64 / g, agg.ticks as f64 / g * 5.0 / 60.0, agg.first_contact as f64 / g);
    println!("击杀来源：炮击 {:.0}%  步兵火力 {:.0}%  近战 {:.0}%", 100.0 * agg.kills_art as f64 / kills, 100.0 * agg.kills_fire as f64 / kills, 100.0 * agg.kills_melee as f64 / kills);
    println!("伤害来源（近战只计未清空阵地的交战）：炮击 {:.0}%  步兵火力 {:.0}%  近战 {:.0}%", 100.0 * agg.dmg_art / dmg, 100.0 * agg.dmg_fire / dmg, 100.0 * agg.dmg_melee / dmg);
    println!("胜方结束时剩余：总兵力 {:.0}%  其中炮兵连 {:.0}%  步兵连 {:.0}%", 100.0 * agg.win_left_frac / g, 100.0 * agg.win_art_left / g, 100.0 * agg.win_inf_left / g);
    println!("堆叠：有部队的格子平均 {:.2} 个连，最多 {} 个连同格", agg.stack_sum / agg.stack_samples as f64, agg.max_stack);
}
