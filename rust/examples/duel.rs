//! 单挑实验：1 个步兵连从不同距离冲向 1 个炮兵连（炮兵由 AI 控制，会开火、会后撤），看能不能冲到脸上。
use project571_rs::engine::*;

fn duel(n_inf: usize, n_art: usize, dist: i32, verbose: bool) {
    let mut w = World::new_scaled_seeded(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1, 2);
    w.units.clear();
    let art_col = 30;
    for k in 0..n_art {
        w.units.push(Unit { id: format!("r-art-{k}"), name: "红炮".into(), faction: Faction::Red, kind: UnitKind::Artillery,
            pos: offset_to_axial(art_col, 4 + k as i32), strength: 20.0, morale: 100.0, supply: 500.0, path: vec![], bombard_target: None,
            move_progress: 0, move_required: 0, attack_penalty: 1.0, entrench: 0, dug_ticks: 0, still: 0 });
    }
    let mut ids = vec![];
    for k in 0..n_inf {
        let id = format!("b-inf-{k}");
        ids.push(id.clone());
        w.units.push(Unit { id, name: "蓝步".into(), faction: Faction::Blue, kind: UnitKind::Infantry,
            pos: offset_to_axial(art_col - dist, 4 + k as i32), strength: 100.0, morale: 100.0, supply: 100.0, path: vec![], bombard_target: None,
            move_progress: 0, move_required: 0, attack_penalty: 1.0, entrench: 0, dug_ticks: 0, still: 0 });
    }
    w.rebuild_occupancy();
    let mut reached = false;
    for t in 1..=200 {
        // 每回合重新下令：每个步兵连各自冲向离自己最近的炮兵（逐个下令，不让全体挤向同一格）
        let arts: Vec<Axial> = w.units.iter().filter(|u| u.faction == Faction::Red).map(|u| u.pos).collect();
        let infs: Vec<(String, Axial)> = w.units.iter().filter(|u| u.faction == Faction::Blue).map(|u| (u.id.clone(), u.pos)).collect();
        for (id, p) in infs {
            if let Some(&tp) = arts.iter().min_by_key(|a| hex_distance(**a, p)) {
                let _ = w.issue_order(&[id], tp, false);
            }
        }
        w.advance();
        let inf: Vec<&Unit> = w.units.iter().filter(|u| u.faction == Faction::Blue).collect();
        let art: Vec<&Unit> = w.units.iter().filter(|u| u.faction == Faction::Red).collect();
        let min_d = inf.iter().flat_map(|i| art.iter().map(move |a| hex_distance(i.pos, a.pos))).min().unwrap_or(99);
        if min_d <= 1 { reached = true; }
        if verbose && (t % 4 == 0 || w.winner.is_some()) {
            let melee = w.events.iter().filter(|e| e.kind == "melee").count(); let fire = w.events.iter().filter(|e| e.summary.contains("火力")).count(); let art_cols: Vec<i32> = art.iter().map(|u| axial_to_offset(u.pos).0).collect(); let inf_cols: Vec<i32> = inf.iter().map(|u| axial_to_offset(u.pos).0).collect();
            println!("  t{:>3} 步兵 {}个 总兵力 {:>4.0} 列{:?}  炮兵 {}个 总兵力 {:>4.0} 列{:?}  最近距离 {}  本回合近战 {} 步兵火力 {}", t, inf.len(), inf.iter().map(|u| u.strength).sum::<f64>(), inf_cols, art.len(), art.iter().map(|u| u.strength).sum::<f64>(), art_cols, min_d, melee, fire);
        }
        if w.winner.is_some() { break; }
    }
    let inf_left: f64 = w.units.iter().filter(|u| u.faction == Faction::Blue).map(|u| u.strength).sum();
    let art_left: f64 = w.units.iter().filter(|u| u.faction == Faction::Red).map(|u| u.strength).sum();
    println!("{} 步兵连 vs {} 炮兵连，开局距离 {:>2} 格：{}  第 {} 回合结束，胜方 {:?}，步兵剩 {:.0}，炮兵剩 {:.0}",
        n_inf, n_art, dist, if reached { "冲到了脸上" } else { "没冲到" }, w.tick, w.winner, inf_left, art_left);
}

fn main() {
    let detail: Vec<i32> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    if detail.len() == 3 {
        duel(detail[0] as usize, detail[1] as usize, detail[2], true);
        return;
    }
    println!("\n== 汇总 ==");
    for (ni, na) in [(1, 1), (3, 3), (5, 5), (10, 10), (20, 20)] {
        for d in [6, 10, 14] {
            duel(ni, na, d, false);
        }
    }
}
