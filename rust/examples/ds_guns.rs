//! 调试用：统计某方炮兵每回合在做什么（开火 / 行军 / 闲着），以及开火目标是否集中。
//! 用法：cargo run --release --example ds_guns -- <blue> <red> <seed> [max_ticks=3000]
use project571_rs::arena::{brain_by_id, fogged_world};
use project571_rs::engine::*;
use std::collections::HashMap;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (blue, red) = (a[0].clone(), a[1].clone());
    let seed: u64 = a[2].parse().unwrap();
    let max_ticks: i32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(3000);
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1000 + seed, 7 * seed + 3);
    w.ai_external = true;
    let mut b = brain_by_id(&blue).unwrap();
    let mut r = brain_by_id(&red).unwrap();
    // [阵营][开火, 行军, 闲着]
    let mut st = [[0u64; 3]; 2];
    let mut tgt_cells = [0u64; 2];
    let mut fire_ticks = [0u64; 2];
    let mut gun_ticks_with_foe_in_range = [0u64; 2];
    let mut idle_with_foe_in_range = [0u64; 2];
    let mut window: Vec<String> = Vec::new();
    while w.winner.is_none() && w.tick < max_ticks {
        let ob = b.plan(&mut fogged_world(&w, Faction::Blue, 11 + seed), Faction::Blue);
        let or = r.plan(&mut fogged_world(&w, Faction::Red, 29 + seed), Faction::Red);
        w.apply_orders(Faction::Blue, &ob);
        w.apply_orders(Faction::Red, &or);
        w.advance();
        for (fi, f) in [Faction::Blue, Faction::Red].iter().enumerate() {
            let mut cells: HashMap<Axial, i32> = HashMap::new();
            let mut fired = 0;
            for u in w.units.iter().filter(|u| u.faction == *f && u.strength > 0.0 && u.kind == UnitKind::Artillery) {
                let foe_in_range = w
                    .units
                    .iter()
                    .any(|e| e.faction != *f && e.strength > 0.0 && (2..=ARTILLERY.range).contains(&hex_distance(e.pos, u.pos)));
                if foe_in_range {
                    gun_ticks_with_foe_in_range[fi] += 1;
                }
                if let Some(t) = u.bombard_target {
                    st[fi][0] += 1;
                    *cells.entry(t).or_default() += 1;
                    fired += 1;
                } else if !u.path.is_empty() {
                    st[fi][1] += 1;
                } else {
                    st[fi][2] += 1;
                    if foe_in_range {
                        idle_with_foe_in_range[fi] += 1;
                    }
                }
            }
            if fired > 0 {
                fire_ticks[fi] += 1;
                tgt_cells[fi] += cells.len() as u64;
            }
        }
        if w.tick % 200 == 0 {
            let cnt = |f: Faction, k: UnitKind| w.units.iter().filter(|u| u.faction == f && u.kind == k && u.strength > 0.0).count();
            window.push(format!(
                "t{:>4} 蓝 步{} 炮{} | 红 步{} 炮{}",
                w.tick,
                cnt(Faction::Blue, UnitKind::Infantry),
                cnt(Faction::Blue, UnitKind::Artillery),
                cnt(Faction::Red, UnitKind::Infantry),
                cnt(Faction::Red, UnitKind::Artillery)
            ));
        }
    }
    let hq = |f: Faction| axial_to_offset(headquarters(w.cols, w.rows, f));
    println!("蓝大本营 {:?} 红大本营 {:?}", hq(Faction::Blue), hq(Faction::Red));
    for f in [Faction::Blue, Faction::Red] {
        let mut v: Vec<String> = w.units.iter().filter(|u| u.faction == f && u.strength > 0.0)
            .map(|u| { let (c, r) = axial_to_offset(u.pos); format!("{}{}({},{}){:.0}", if u.kind == UnitKind::Infantry {"步"} else {"炮"}, "", c, r, u.strength) }).collect();
        v.sort();
        println!("{:?} 终局: {}", f, v.join(" "));
    }
    println!("{} 对 {}，种子 {}，结束于第 {} 回合，胜方 {:?}", blue, red, seed, w.tick, w.winner);
    for l in &window {
        println!("  {l}");
    }
    for (fi, name) in ["蓝", "红"].iter().enumerate() {
        let tot = (st[fi][0] + st[fi][1] + st[fi][2]).max(1) as f64;
        println!(
            "{name}方炮兵（门·回合）：开火 {:.0}%｜行军 {:.0}%｜闲着 {:.0}%（其中射程内明明有敌人 {:.0}%）｜开火回合平均同时打 {:.1} 个格子",
            st[fi][0] as f64 / tot * 100.0,
            st[fi][1] as f64 / tot * 100.0,
            st[fi][2] as f64 / tot * 100.0,
            idle_with_foe_in_range[fi] as f64 / tot * 100.0,
            tgt_cells[fi] as f64 / fire_ticks[fi].max(1) as f64
        );
    }
}
