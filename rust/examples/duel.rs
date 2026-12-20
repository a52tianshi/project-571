//! 单挑实验：1 个步兵连从不同距离冲向 1 个炮兵连（炮兵由 AI 控制，会开火、会后撤），看能不能冲到脸上。
use project571_rs::engine::*;

fn duel(n_inf: usize, n_art: usize, dist: i32, verbose: bool) {
    let mut w = World::new_scaled_seeded(GameMode::Pve, Doctrine::Balanced, Doctrine::Balanced, 100, 1, 2);
    w.units.clear();
    let row = 16;
    let art_col = 30;
    for k in 0..n_art {
        w.units.push(Unit { id: format!("r-art-{k}"), name: "红炮".into(), faction: Faction::Red, kind: UnitKind::Artillery,
            pos: offset_to_axial(art_col, row + 2 * k as i32), strength: 60.0, morale: 100.0, path: vec![], bombard_target: None,
            move_progress: 0, move_required: 0, attack_penalty: 1.0 });
    }
    let mut ids = vec![];
    for k in 0..n_inf {
        let id = format!("b-inf-{k}");
        ids.push(id.clone());
        w.units.push(Unit { id, name: "蓝步".into(), faction: Faction::Blue, kind: UnitKind::Infantry,
            pos: offset_to_axial(art_col - dist, row + 2 * k as i32), strength: 100.0, morale: 100.0, path: vec![], bombard_target: None,
            move_progress: 0, move_required: 0, attack_penalty: 1.0 });
    }
    w.rebuild_occupancy();
    let mut reached = false;
    for t in 1..=200 {
        // 每回合重新下令：冲向最近的炮兵
        let target = w.units.iter().filter(|u| u.faction == Faction::Red).map(|u| u.pos).next();
        let alive_inf: Vec<String> = w.units.iter().filter(|u| u.faction == Faction::Blue).map(|u| u.id.clone()).collect();
        if let (Some(tp), false) = (target, alive_inf.is_empty()) {
            let _ = w.issue_order(&alive_inf, tp, false);
        }
        w.advance();
        let inf: Vec<&Unit> = w.units.iter().filter(|u| u.faction == Faction::Blue).collect();
        let art: Vec<&Unit> = w.units.iter().filter(|u| u.faction == Faction::Red).collect();
        let min_d = inf.iter().flat_map(|i| art.iter().map(move |a| hex_distance(i.pos, a.pos))).min().unwrap_or(99);
        if min_d <= 1 { reached = true; }
        if verbose && (t % 4 == 0 || w.winner.is_some()) {
            println!("  t{:>3} 步兵兵力 {:?}  炮兵兵力 {:?}  最近距离 {}", t, inf.iter().map(|u| u.strength.round()).collect::<Vec<_>>(), art.iter().map(|u| u.strength.round()).collect::<Vec<_>>(), min_d);
        }
        if w.winner.is_some() { break; }
    }
    let inf_left: f64 = w.units.iter().filter(|u| u.faction == Faction::Blue).map(|u| u.strength).sum();
    let art_left: f64 = w.units.iter().filter(|u| u.faction == Faction::Red).map(|u| u.strength).sum();
    println!("{} 步兵连 vs {} 炮兵连，开局距离 {:>2} 格：{}  第 {} 回合结束，胜方 {:?}，步兵剩 {:.0}，炮兵剩 {:.0}",
        n_inf, n_art, dist, if reached { "冲到了脸上" } else { "没冲到" }, w.tick, w.winner, inf_left, art_left);
}

fn main() {
    println!("== 详细过程：1 步兵连 vs 1 炮兵连，距离 12 ==");
    duel(1, 1, 12, true);
    println!("\n== 汇总 ==");
    for (ni, na) in [(1, 1), (2, 1), (3, 1), (5, 2)] {
        for d in [6, 10, 14] {
            duel(ni, na, d, false);
        }
    }
}
