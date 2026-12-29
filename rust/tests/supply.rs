//! 骑兵、运输队、补给。
use project571_rs::engine::*;

fn unit_of(id: &str, faction: Faction, kind: UnitKind, pos: Axial) -> Unit {
    let t = tpl(kind);
    Unit { id: id.into(), name: id.into(), faction, kind, pos, strength: t.max_strength, morale: t.max_morale, supply: t.max_supply, path: vec![], bombard_target: None, move_progress: 0, move_required: 0, attack_penalty: 1.0, entrench: 0, dug_ticks: 0, still: 0 }
}

fn unit(id: &str, faction: Faction, pos: Axial) -> Unit {
    unit_of(id, faction, UnitKind::Infantry, pos)
}

/// 远离对方的两个连（防止一方没兵直接判负）
fn duel() -> World {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead);
    w.disable_variance = true;
    w.ai_external = true;
    w.units = vec![unit("b-far", Faction::Blue, offset_to_axial(2, 2)), unit("r-far", Faction::Red, offset_to_axial(65, 53))];
    w
}

fn get<'a>(w: &'a World, id: &str) -> Option<&'a Unit> {
    w.units.iter().find(|u| u.id == id)
}

fn get_mut<'a>(w: &'a mut World, id: &str) -> &'a mut Unit {
    w.units.iter_mut().find(|u| u.id == id).unwrap()
}

#[test]
fn default_side_has_new_composition() {
    let w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1, 2);
    assert_eq!((w.cols, w.rows), (68, 56));
    for f in [Faction::Blue, Faction::Red] {
        let n = |k: UnitKind| w.units.iter().filter(|u| u.faction == f && u.kind == k).count();
        assert_eq!((n(UnitKind::Infantry), n(UnitKind::Artillery), n(UnitKind::Cavalry), n(UnitKind::Transport)), (80, 20, 4, 20), "{f:?}");
    }
    for u in &w.units {
        assert_eq!(u.supply, tpl(u.kind).max_supply, "{}", u.id);
        if u.kind == UnitKind::Transport {
            assert_eq!(u.morale, 0.0);
        }
    }
}

#[test]
fn cavalry_moves_one_hex_per_tick() {
    let mut w = duel();
    let a = offset_to_axial(20, 20);
    w.units.push(unit_of("c", Faction::Blue, UnitKind::Cavalry, a));
    assert!(w.apply_orders(Faction::Blue, &[Order { unit: "c".into(), move_to: Some(offset_to_axial(26, 20)), ..Default::default() }]).is_empty());
    for _ in 0..3 {
        w.advance();
    }
    assert_eq!(hex_distance(get(&w, "c").unwrap().pos, a), 3);
}

#[test]
fn transport_speed_alternates_four_and_five() {
    assert_eq!(move_speed(UnitKind::Transport, 1) + move_speed(UnitKind::Transport, 2), 9);
    assert_eq!(move_speed(UnitKind::Infantry, 1), 3);
    assert_eq!(move_speed(UnitKind::Cavalry, 2), 6);
}

/// 空车运输队回大本营：12 回合走 9 格（平均每回合 1.5 格，步兵的 1.5 倍）
#[test]
fn transport_moves_three_hexes_in_two_ticks_on_average() {
    let mut w = duel();
    let hq = headquarters(w.cols, w.rows, Faction::Blue);
    let (hc, hr) = axial_to_offset(hq);
    let a = offset_to_axial(hc + 9, hr);
    let mut t = unit_of("t", Faction::Blue, UnitKind::Transport, a);
    t.supply = 0.0;
    w.units.push(t);
    let route = w.find_route(a, Faction::Blue, hq);
    assert_eq!(route.len(), 9);
    get_mut(&mut w, "t").path = route;
    let mut left = Vec::new();
    for _ in 0..12 {
        w.advance();
        left.push(hex_distance(get(&w, "t").unwrap().pos, hq));
    }
    assert!((4..=5).contains(&left[5]), "6 回合后离大本营 {}", left[5]);
    assert_eq!(left[11], 0, "12 回合后离大本营 {}", left[11]);
}

#[test]
fn transports_do_not_count_for_victory() {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead);
    w.ai_external = true;
    w.units = vec![unit("b", Faction::Blue, offset_to_axial(2, 2)), unit_of("rt", Faction::Red, UnitKind::Transport, offset_to_axial(60, 50))];
    w.advance();
    assert_eq!(w.winner, Some(Faction::Blue));

    let mut w = World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead);
    w.ai_external = true;
    let hq_r = headquarters(w.cols, w.rows, Faction::Red);
    w.units = vec![unit("b", Faction::Blue, offset_to_axial(2, 2)), unit("r", Faction::Red, offset_to_axial(40, 2)), unit_of("bt", Faction::Blue, UnitKind::Transport, hq_r)];
    w.advance();
    assert_eq!(w.hq_hold[0], 0);
}

#[test]
fn transport_does_not_dilute_stack_attack() {
    let mut w = duel();
    let a = offset_to_axial(20, 20);
    w.units.push(unit("i", Faction::Blue, a));
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, a));
    w.rebuild_occupancy();
    assert_eq!(get(&w, "i").unwrap().attack_penalty, 1.0);
}

#[test]
fn cavalry_projects_zoc() {
    let mut w = duel();
    let c = offset_to_axial(40, 30);
    let mut cav = unit_of("cav", Faction::Red, UnitKind::Cavalry, c);
    cav.still = DEPLOY_TICKS;
    w.units.push(cav);
    let n = c.neighbors();
    w.units.push(unit("b", Faction::Blue, n[0]));
    get_mut(&mut w, "b").path = vec![n[1]];
    w.advance();
    assert_eq!(get(&w, "b").unwrap().move_required, HEX_MOVE_COST * ZOC_MOVE_MULT);
}
