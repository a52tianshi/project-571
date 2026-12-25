//! 近战：每个连用自己的攻防结算，攻击、防御不先加总。
use project571_rs::engine::*;

fn unit(id: &str, faction: Faction, pos: Axial) -> Unit {
    Unit { id: id.into(), name: id.into(), faction, kind: UnitKind::Infantry, pos, strength: 100.0, morale: 100.0, path: vec![], bombard_target: None, move_progress: 0, move_required: 0, attack_penalty: 1.0, entrench: 0, dug_ticks: 0, still: 0 }
}

/// 5 个连从 5 个方向围攻一个没有工事的连：
/// 每个攻方 18 × 夹击 1.8 = 32.4 对防御 24 → (0.14×24 + 0.38×8.4)×0.15 = 0.9828，5 个相加 4.914；
/// 守方 18 分别打每个攻方（防御 24）→ 每个攻方掉 max(1.5, 2.52)×0.15 = 0.378，合计 1.89。
#[test]
fn each_company_uses_its_own_attack_and_defense() {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead);
    w.disable_variance = true;
    w.ai_external = true;
    let c = offset_to_axial(40, 30);
    let ring = [(1, 0), (1, -1), (0, -1), (-1, 0), (-1, 1)];
    w.units = vec![unit("r", Faction::Red, c)];
    for (k, (dq, dr)) in ring.iter().enumerate() {
        w.units.push(unit(&format!("b{k}"), Faction::Blue, Axial { q: c.q + dq, r: c.r + dr }));
    }
    w.units.push(unit("b-far", Faction::Blue, offset_to_axial(2, 2)));
    w.units.push(unit("r-far", Faction::Red, offset_to_axial(89, 61)));
    let orders: Vec<_> = (0..5).map(|k| project571_rs::engine::Order { unit: format!("b{k}"), path: Some(vec![c]), ..Default::default() }).collect();
    assert!(w.apply_orders(Faction::Blue, &orders).is_empty());
    w.advance();
    let r = w.units.iter().find(|u| u.id == "r").unwrap();
    // 守方停着，这一回合朝一个方向挖出 1 点工事（近战满值减 45%），只护正面 3 个方向来的攻方
    let want = 5.0 * 0.9828 - 3.0 * 0.9828 * 0.45 / 240.0;
    assert!((100.0 - r.strength - want).abs() < 1e-6, "守方掉 {}", 100.0 - r.strength);
    for k in 0..5 {
        let b = w.units.iter().find(|u| u.id == format!("b{k}")).unwrap();
        assert!((100.0 - b.strength - 0.378).abs() < 1e-9, "b{k} 掉 {}", 100.0 - b.strength);
    }
}
