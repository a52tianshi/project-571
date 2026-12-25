//! 诊断：合围歼灭 vs 某流派一局的兵力曲线。用法：-- <流派> <种子> [蓝/红=blue]
use project571_rs::arena::{fogged_world, plan_doctrine};
use project571_rs::encircle::Encircle;
use project571_rs::engine::*;
thread_local! { static DIRS: std::cell::RefCell<[(usize, usize); 2]> = const { std::cell::RefCell::new([(0, 0); 2]) }; }
thread_local! { static LOSS: std::cell::RefCell<(f64, f64)> = const { std::cell::RefCell::new((0.0, 0.0)) }; }
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let d = Doctrine::parse(a.first().map(|s| s.as_str()).unwrap_or("spearhead")).unwrap();
    let seed: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let side = if a.get(2).map(|s| s.as_str()) == Some("red") { Faction::Red } else { Faction::Blue };
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1000 + seed, 7 * seed + 3);
    w.ai_external = true;
    let mut ai = Encircle::new();
    while w.winner.is_none() && w.tick < 1500 {
        let o = ai.plan(&fogged_world(&w, side, 11), side);
        w.apply_orders(side, &o);
        { let mut fw = fogged_world(&w, side.enemy(), 29); let o = plan_doctrine(&mut fw, side.enemy(), d); w.apply_orders(side.enemy(), &o); }
        let before: Vec<(String, Axial, i32, i32, i32)> = w.units.iter().filter(|u| u.faction == side && u.kind == UnitKind::Artillery).map(|u| {
            let ei = w.units.iter().filter(|e| e.faction != side && e.kind == UnitKind::Infantry).map(|e| hex_distance(e.pos, u.pos)).min().unwrap_or(99);
            let ea = w.units.iter().filter(|e| e.faction != side && e.kind == UnitKind::Artillery).map(|e| hex_distance(e.pos, u.pos)).min().unwrap_or(99);
            let oi = w.units.iter().filter(|e| e.faction == side && e.kind == UnitKind::Infantry).map(|e| hex_distance(e.pos, u.pos)).min().unwrap_or(99);
            (u.id.clone(), u.pos, ei, ea, oi)
        }).collect();
        let str_before: std::collections::HashMap<String, (f64, Axial)> = w.units.iter().filter(|u| u.faction == side).map(|u| (u.id.clone(), (u.strength, u.pos))).collect();
        w.advance();
        {
            let mut melee_at: std::collections::HashSet<Axial> = std::collections::HashSet::new();
            for e in w.events.iter().filter(|e| e.kind == "melee") {
                melee_at.insert(e.at);
                for f in &e.from { melee_at.insert(*f); }
                let ours_defending = str_before.values().any(|(_, p)| *p == e.at);
                DIRS.with(|d| { let mut d = d.borrow_mut(); let k = if ours_defending { 0 } else { 1 }; d[k].0 += e.from.len(); d[k].1 += 1; });
            }
            let (mut r, mut m) = (0.0, 0.0);
            for (id, (s0, p0)) in &str_before {
                let s1 = w.units.iter().find(|u| &u.id == id).map(|u| u.strength).unwrap_or(0.0);
                let loss = s0 - s1;
                if loss > 0.0 { if melee_at.contains(p0) { m += loss } else { r += loss } }
            }
            LOSS.with(|l| { let mut l = l.borrow_mut(); l.0 += r; l.1 += m; });
        }
        for (id, _p, ei, ea, oi) in before {
            if !w.units.iter().any(|u| u.id == id) {
                println!("   T{} 我炮 {} 阵亡：最近敌步兵 {} 格，最近敌炮 {} 格，最近己方步兵 {} 格", w.tick, id, ei, ea, oi);
            }
        }
        if w.tick % 10 == 0 || w.winner.is_some() {
            let st = |f: Faction, k: UnitKind| {
                let v: Vec<&Unit> = w.units.iter().filter(|u| u.faction == f && u.kind == k).collect();
                format!("{:>3}连/{:>5.0}", v.len(), v.iter().map(|u| u.strength).sum::<f64>())
            };
            let near = |f: Faction| {
                let mine: Vec<Axial> = w.units.iter().filter(|u| u.faction == f).map(|u| u.pos).collect();
                let theirs: Vec<Axial> = w.units.iter().filter(|u| u.faction != f).map(|u| u.pos).collect();
                mine.iter().filter(|&&p| theirs.iter().any(|&q| hex_distance(p, q) == 1)).count()
            };
            let (lr, lm) = LOSS.with(|l| std::mem::take(&mut *l.borrow_mut()));
            let hexes: std::collections::HashSet<Axial> = w.units.iter().filter(|u| u.faction == side).map(|u| u.pos).collect();
            let mine = w.units.iter().filter(|u| u.faction == side).count();
            let dd = DIRS.with(|d| std::mem::take(&mut *d.borrow_mut()));
            println!("        近10回合近战：敌攻我 {} 次 平均 {:.2} 方向；我攻敌 {} 次 平均 {:.2} 方向", dd[0].1, dd[0].0 as f64 / dd[0].1.max(1) as f64, dd[1].1, dd[1].0 as f64 / dd[1].1.max(1) as f64);
            println!("        近10回合我方损失：远程 {:>5.0} 近战 {:>5.0}；每格平均 {:.2} 连", lr, lm, mine as f64 / hexes.len().max(1) as f64);
            println!("T{:>4} 我 步{} 炮{} 贴敌{:>3} | 敌 步{} 炮{} 贴敌{:>3}  assault={}", w.tick,
                st(side, UnitKind::Infantry), st(side, UnitKind::Artillery), near(side),
                st(side.enemy(), UnitKind::Infantry), st(side.enemy(), UnitKind::Artillery), near(side.enemy()), ai.assault_started());
        }
    }
    println!("{:?} {}", w.winner, w.win_reason);
}
