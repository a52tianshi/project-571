//! 指挥链指令时间表：跑一局 ai-指挥链 对 <对手>，每 N 回合记下每个编队收到的策略、自报状态和实际执行（存活、射程内、贴脸、行军、炮击、损失、离敌距离、炮离本编队步兵距离），输出 JSON。
//! 用法：cargo run --release --example chain_timeline -- <对手> <seed> <blue|red> <每几回合> <输出.json>
use project571_rs::arena::{brain_by_id, fogged_world, Brain};
use project571_rs::engine::*;
use std::collections::HashMap;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (foe, seed, side, every, out) = (a[1].as_str(), a[2].parse::<u64>().unwrap(), if a[3] == "red" { Faction::Red } else { Faction::Blue }, a[4].parse::<i32>().unwrap(), a[5].clone());
    let me = "ai-指挥链";
    let (bn, rn) = if side == Faction::Blue { (me, foe) } else { (foe, me) };
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1000 + seed, 7 * seed + 3);
    w.ai_external = true;
    let mut b = brain_by_id(bn).unwrap(); let mut r = brain_by_id(rn).unwrap();
    let mut rows: Vec<String> = Vec::new();
    let mut last_snap: HashMap<String, f64> = w.units.iter().map(|u| (u.id.clone(), u.strength)).collect();
    loop {
        let ob = b.plan(&mut fogged_world(&w, Faction::Blue, 11 + seed), Faction::Blue);
        let or = r.plan(&mut fogged_world(&w, Faction::Red, 29 + seed), Faction::Red);
        w.apply_orders(Faction::Blue, &ob); w.apply_orders(Faction::Red, &or); w.advance();
        let done = w.winner.is_some() || w.tick >= 3000;
        if w.tick % every == 0 || done {
            let mine: &Brain = if side == Faction::Blue { &b } else { &r };
            let Brain::AiZhihuilian(ai) = mine else { panic!() };
            let foes: Vec<&Unit> = w.units.iter().filter(|u| u.faction != side && u.strength > 0.0).collect();
            let own_s: f64 = w.units.iter().filter(|u| u.faction == side).map(|u| u.strength.max(0.0)).sum();
            let foe_s: f64 = foes.iter().map(|u| u.strength).sum();
            let mut forms = Vec::new();
            for (name, level, parent, pol, st, ids) in ai.formation_table() {
                let us: Vec<&Unit> = ids.iter().filter_map(|id| w.units.iter().find(|u| &u.id == id)).collect();
                let alive: Vec<&&Unit> = us.iter().filter(|u| u.strength > 0.0).collect();
                let inf = alive.iter().filter(|u| u.kind == UnitKind::Infantry).count();
                let art = alive.iter().filter(|u| u.kind == UnitKind::Artillery).count();
                let dmin = |u: &Unit| foes.iter().map(|e| hex_distance(e.pos, u.pos)).min().unwrap_or(99);
                let melee = alive.iter().filter(|u| u.kind == UnitKind::Infantry && dmin(u) <= 1).count();
                let fire = alive.iter().filter(|u| u.kind == UnitKind::Infantry && dmin(u) == 2).count();
                let moving = alive.iter().filter(|u| !u.path.is_empty()).count();
                let gun_fire = alive.iter().filter(|u| u.kind == UnitKind::Artillery && u.bombard_target.is_some()).count();
                let lost: f64 = us.iter().map(|u| last_snap.get(&u.id).copied().unwrap_or(u.strength) - u.strength.max(0.0)).sum();
                let near: Vec<i32> = alive.iter().filter(|u| u.kind == UnitKind::Infantry).map(|u| dmin(u)).collect();
                let infs: Vec<&Unit> = alive.iter().filter(|u| u.kind == UnitKind::Infantry).map(|u| **u).collect();
                let gd: Vec<i32> = alive.iter().filter(|u| u.kind == UnitKind::Artillery).filter_map(|g| infs.iter().map(|i| hex_distance(i.pos, g.pos)).min()).collect();
                let gdist = if gd.is_empty() || infs.is_empty() { -1.0 } else { gd.iter().sum::<i32>() as f64 / gd.len() as f64 };
                let avgd = if near.is_empty() { -1.0 } else { near.iter().map(|&d| d.min(30) as f64).sum::<f64>() / near.len() as f64 };
                forms.push(format!(
                    "{{\"name\":\"{name}\",\"level\":{level},\"parent\":{},\"policy\":\"{pol}\",\"state\":\"{st}\",\"inf\":{inf},\"art\":{art},\"melee\":{melee},\"fire\":{fire},\"moving\":{moving},\"gunfire\":{gun_fire},\"lost\":{:.0},\"avgd\":{:.1},\"gdist\":{:.1}}}",
                    parent.map(|p| p as i64).unwrap_or(-1), lost, avgd, gdist));
            }
            rows.push(format!("{{\"tick\":{},\"own\":{:.0},\"foe\":{:.0},\"forms\":[{}]}}", w.tick, own_s, foe_s, forms.join(",")));
            last_snap = w.units.iter().map(|u| (u.id.clone(), u.strength.max(0.0))).collect();
        }
        if done { break; }
    }
    let res = match w.winner { Some(f) if f == side => "胜", Some(_) => "负", None => "平" };
    std::fs::write(&out, format!("{{\"foe\":\"{foe}\",\"seed\":{seed},\"side\":\"{}\",\"result\":\"{res}\",\"end\":{},\"rows\":[{}]}}", a[3], w.tick, rows.join(",\n"))).unwrap();
    println!("{foe} {res} 第{}回合 {} 行", w.tick, rows.len());
}
