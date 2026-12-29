//! 组织度：挨打掉组织度、不交战时恢复、低组织度不能进攻、归零溃退、被围投降。
use project571_rs::engine::*;

fn unit(id: &str, faction: Faction, pos: Axial) -> Unit {
    Unit { id: id.into(), name: id.into(), faction, kind: UnitKind::Infantry, pos, strength: 100.0, morale: 100.0, path: vec![], bombard_target: None, move_progress: 0, move_required: 0, attack_penalty: 1.0, entrench: 0, dug_ticks: 0, still: 0 }
}

/// 远离对方的两个连（防止一方没兵直接判负）
fn duel() -> World {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead);
    w.disable_variance = true;
    w.ai_external = true;
    w.units = vec![unit("b-far", Faction::Blue, offset_to_axial(2, 2)), unit("r-far", Faction::Red, offset_to_axial(89, 61))];
    w
}

fn get<'a>(w: &'a World, id: &str) -> Option<&'a Unit> {
    w.units.iter().find(|u| u.id == id)
}

fn get_mut<'a>(w: &'a mut World, id: &str) -> &'a mut Unit {
    w.units.iter_mut().find(|u| u.id == id).unwrap()
}

fn attack(w: &mut World, f: Faction, id: &str, to: Axial) {
    assert!(w.apply_orders(f, &[Order { unit: id.into(), path: Some(vec![to]), ..Default::default() }]).is_empty());
}

fn org_matches_loss(u: &Unit) {
    let lost_org = 100.0 - u.morale;
    let lost_str = tpl(u.kind).max_strength - u.strength;
    assert!(lost_str > 0.0, "{} 没挨打", u.id);
    assert!((lost_org - ORG_DMG_RATIO * lost_str).abs() < 1e-9, "{}：掉兵力 {} 掉组织度 {}", u.id, lost_str, lost_org);
}

#[test]
fn org_drops_five_times_strength_loss() {
    let mut w = duel();
    let (a, d) = (offset_to_axial(40, 30), offset_to_axial(41, 30));
    w.units.push(unit("b", Faction::Blue, a));
    w.units.push(unit("r", Faction::Red, d));
    attack(&mut w, Faction::Blue, "b", d);
    w.advance();
    org_matches_loss(get(&w, "b").unwrap());
    org_matches_loss(get(&w, "r").unwrap());
}

#[test]
fn bombarded_unit_loses_org_too() {
    let mut w = duel();
    let b = offset_to_axial(40, 30);
    w.units.push(unit("b", Faction::Blue, b));
    let mut gun = unit("g", Faction::Red, offset_to_axial(45, 30));
    gun.kind = UnitKind::Artillery;
    gun.strength = ARTILLERY.max_strength;
    w.units.push(gun);
    assert!(w.apply_orders(Faction::Red, &[Order { unit: "g".into(), bombard: Some(b), ..Default::default() }]).is_empty());
    w.advance();
    org_matches_loss(get(&w, "b").unwrap());
}

#[test]
fn org_recovers_when_idle_and_half_when_marching() {
    let mut w = duel();
    w.units.push(unit("still", Faction::Blue, offset_to_axial(10, 10)));
    w.units.push(unit("walk", Faction::Blue, offset_to_axial(10, 20)));
    get_mut(&mut w, "still").morale = 50.0;
    get_mut(&mut w, "walk").morale = 50.0;
    assert!(w.apply_orders(Faction::Blue, &[Order { unit: "walk".into(), move_to: Some(offset_to_axial(10, 40)), ..Default::default() }]).is_empty());
    w.advance();
    assert!((get(&w, "still").unwrap().morale - (50.0 + ORG_REGAIN)).abs() < 1e-9);
    assert!((get(&w, "walk").unwrap().morale - (50.0 + ORG_REGAIN / 2.0)).abs() < 1e-9);
    get_mut(&mut w, "still").morale = 99.5;
    w.advance();
    assert_eq!(get(&w, "still").unwrap().morale, ORG_MAX);
}

#[test]
fn low_org_cannot_start_attack() {
    let mut w = duel();
    let (a, d) = (offset_to_axial(40, 30), offset_to_axial(41, 30));
    w.units.push(unit("b", Faction::Blue, a));
    w.units.push(unit("r", Faction::Red, d));
    get_mut(&mut w, "b").morale = ORG_ATTACK_MIN - 1.0;
    attack(&mut w, Faction::Blue, "b", d);
    w.advance();
    assert_eq!(get(&w, "r").unwrap().strength, 100.0);
    assert_eq!(get(&w, "b").unwrap().pos, a);
}
