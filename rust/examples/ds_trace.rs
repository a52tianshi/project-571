//! 调试用：两个 AI 打一局，每 N 回合打印双方存活连数/兵力/大本营占领进度/兵力重心列。
//! 有单位被歼灭时打印（蓝/红 炮兵/步兵 在哪个格子）。
//! 用法：cargo run --release --example ds_trace -- <blue> <red> <seed> [every=100] [max_ticks=3000]
use project571_rs::arena::{brain_by_id, fogged_world};
use project571_rs::engine::*;
use std::collections::HashMap;

fn col_range(w: &World, f: Faction, k: UnitKind) -> String {
    let v: Vec<i32> = w
        .units
        .iter()
        .filter(|u| u.faction == f && u.kind == k && u.strength > 0.0)
        .map(|u| axial_to_offset(u.pos).0)
        .collect();
    if v.is_empty() {
        return "-".into();
    }
    let mn = *v.iter().min().unwrap();
    let mx = *v.iter().max().unwrap();
    let avg = v.iter().sum::<i32>() as f64 / v.len() as f64;
    format!("{:.0}[{}..{}]", avg, mn, mx)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        eprintln!("usage: ds_trace <blue> <red> <seed> [every] [max_ticks] [deaths]");
        return;
    }
    let blue = a[0].clone();
    let red = a[1].clone();
    let seed: u64 = a[2].parse().unwrap();
    let every: i32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(100);
    let max_ticks: i32 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(3000);
    let deaths = a.get(5).map(|s| s == "deaths").unwrap_or(false);

    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1000 + seed, 7 * seed + 3);
    w.ai_external = true;
    let mut b = brain_by_id(&blue).unwrap();
    let mut r = brain_by_id(&red).unwrap();
    let mut next = every;
    let mut prev: HashMap<String, (Faction, UnitKind, i32, i32, f64)> = HashMap::new();
    while w.winner.is_none() && w.tick < max_ticks {
        prev.clear();
        for u in &w.units {
            if u.strength > 0.0 {
                let (c, rr) = axial_to_offset(u.pos);
                prev.insert(u.id.clone(), (u.faction, u.kind, c, rr, u.strength));
            }
        }
        let ob = b.plan(&mut fogged_world(&w, Faction::Blue, 11 + seed), Faction::Blue);
        let or = r.plan(&mut fogged_world(&w, Faction::Red, 29 + seed), Faction::Red);
        w.apply_orders(Faction::Blue, &ob);
        w.apply_orders(Faction::Red, &or);
        w.advance();
        if deaths {
            let alive: std::collections::HashSet<&str> =
                w.units.iter().filter(|u| u.strength > 0.0).map(|u| u.id.as_str()).collect();
            let mut dead: Vec<_> = prev.iter().filter(|(id, _)| !alive.contains(id.as_str())).collect();
            dead.sort_by_key(|(id, _)| id.clone());
            for (id, (f, k, c, rr, s)) in dead {
                println!(
                    "  t{:4} 阵亡 {:?} {:?} {} at ({},{}) str{:.0}",
                    w.tick, f, k, id, c, rr, s
                );
            }
            prev.retain(|id, _| alive.contains(id.as_str()));
            for ev in w.events.iter().filter(|e| e.destroyed > 0).take(6) {
                println!("       [{}] {} at ({},{})", ev.kind, ev.summary, axial_to_offset(ev.at).0, axial_to_offset(ev.at).1);
            }
        }
        if w.tick >= next {
            next += every;
            let stat = |f: Faction| {
                let us: Vec<&Unit> = w.units.iter().filter(|u| u.faction == f && u.strength > 0.0).collect();
                let inf = us.iter().filter(|u| u.kind == UnitKind::Infantry).count();
                let art = us.iter().filter(|u| u.kind == UnitKind::Artillery).count();
                let str: f64 = us.iter().map(|u| u.strength).sum();
                (inf, art, str as i32)
            };
            let (bi, ba, bs) = stat(Faction::Blue);
            let (ri, ra, rs) = stat(Faction::Red);
            println!(
                "t{:4} | BLUE inf{:3} art{:2} str{:5} hold{:3} infC{} artC{} | RED inf{:3} art{:2} str{:5} hold{:3} infC{} artC{}",
                w.tick, bi, ba, bs, w.hq_hold[0], col_range(&w, Faction::Blue, UnitKind::Infantry), col_range(&w, Faction::Blue, UnitKind::Artillery),
                ri, ra, rs, w.hq_hold[1], col_range(&w, Faction::Red, UnitKind::Infantry), col_range(&w, Faction::Red, UnitKind::Artillery)
            );
        }
    }
    println!(
        "END tick={} winner={:?} reason={} | blue_left={} red_left={}",
        w.tick,
        w.winner,
        w.win_reason,
        w.units.iter().filter(|u| u.faction == Faction::Blue && u.strength > 0.0).count(),
        w.units.iter().filter(|u| u.faction == Faction::Red && u.strength > 0.0).count()
    );
}
