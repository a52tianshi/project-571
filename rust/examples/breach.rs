//! 突破诊断：① AI 对 AI 时双方步兵的前沿位置随时间的变化；② 人打 AI 时把全部蓝方步兵一次性下令打同一个目标会怎样。
use project571_rs::engine::*;
use std::collections::HashMap;

fn cols_of(w: &World, f: Faction, k: UnitKind) -> Vec<i32> {
    let mut v: Vec<i32> = w.units.iter().filter(|u| u.faction == f && u.kind == k).map(|u| axial_to_offset(u.pos).0).collect();
    v.sort();
    v
}
fn max_stack(w: &World, f: Faction) -> usize {
    let mut m: HashMap<(i32, i32), usize> = HashMap::new();
    for u in w.units.iter().filter(|u| u.faction == f) { *m.entry((u.pos.q, u.pos.r)).or_insert(0) += 1; }
    m.values().copied().max().unwrap_or(0)
}

fn main() {
    println!("== ① AI 对 AI（均衡 vs 均衡）：蓝步兵列号 [最西 / 中位 / 最东]，红步兵列号 [最西 / 中位 / 最东]；蓝炮兵在第 6 列附近，红炮兵在第 39 列附近 ==");
    let mut w = World::new_scaled_seeded(GameMode::Eve, Doctrine::Spearhead, Doctrine::Spearhead, 100, 77, 78);
    let mut captures = 0;
    while w.winner.is_none() && w.tick < 400 {
        w.advance();
        captures += w.events.iter().filter(|e| e.summary.contains("突破夺格")).count();
        if w.tick % 15 == 0 {
            let b = cols_of(&w, Faction::Blue, UnitKind::Infantry);
            let r = cols_of(&w, Faction::Red, UnitKind::Infantry);
            let ba = cols_of(&w, Faction::Blue, UnitKind::Artillery);
            let ra = cols_of(&w, Faction::Red, UnitKind::Artillery);
            let f = |v: &Vec<i32>| if v.is_empty() { "全灭".to_string() } else { format!("{:>2}/{:>2}/{:>2} ({}个)", v[0], v[v.len() / 2], v[v.len() - 1], v.len()) };
            println!("t{:>3} 蓝步兵 {}  红步兵 {}  蓝炮 {}  红炮 {}  累计夺格 {}", w.tick, f(&b), f(&r), f(&ba), f(&ra), captures);
        }
    }
    println!("结束：第 {} 回合 胜方 {:?}", w.tick, w.winner);

    println!("\n== ② 人打 AI：每 3 回合把全部蓝方步兵框选后右键下令攻击红方炮兵中心（红方 AI=均衡） ==");
    let mut w = World::new_scaled_seeded(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead, 100, 77, 78);
    let mut reached_art = false;
    while w.winner.is_none() && w.tick < 400 {
        if w.tick % 3 == 0 {
            let ids: Vec<String> = w.units.iter().filter(|u| u.faction == Faction::Blue && u.kind == UnitKind::Infantry).map(|u| u.id.clone()).collect();
            let arts: Vec<Axial> = w.units.iter().filter(|u| u.faction == Faction::Red && u.kind == UnitKind::Artillery).map(|u| u.pos).collect();
            if let Some(&t) = arts.get(arts.len() / 2) { let _ = w.issue_order(&ids, t, false); }
        }
        w.advance();
        let arts: Vec<Axial> = w.units.iter().filter(|u| u.faction == Faction::Red && u.kind == UnitKind::Artillery).map(|u| u.pos).collect();
        if w.units.iter().any(|u| u.faction == Faction::Blue && u.kind == UnitKind::Infantry && arts.iter().any(|a| hex_distance(*a, u.pos) <= 1)) { reached_art = true; }
        if w.tick % 15 == 0 {
            let b = cols_of(&w, Faction::Blue, UnitKind::Infantry);
            let r = cols_of(&w, Faction::Red, UnitKind::Infantry);
            let f = |v: &Vec<i32>| if v.is_empty() { "全灭".to_string() } else { format!("{:>2}/{:>2}/{:>2} ({}个)", v[0], v[v.len() / 2], v[v.len() - 1], v.len()) };
            println!("t{:>3} 蓝步兵 {}  红步兵 {}  蓝方最大同格堆叠 {}  红方最大同格堆叠 {}", w.tick, f(&b), f(&r), max_stack(&w, Faction::Blue), max_stack(&w, Faction::Red));
        }
    }
    println!("结束：第 {} 回合 胜方 {:?}，蓝步兵是否摸到过红方炮兵：{}", w.tick, w.winner, reached_art);
}
