//! 步兵可以边走边打（2 格内直射）；炮兵只能“跑或打”：在行军就不开炮，开炮就不走。
use project571_rs::engine::*;

fn unit(id: &str, f: Faction, kind: UnitKind, pos: Axial) -> Unit {
    Unit {
        id: id.into(),
        name: id.into(),
        faction: f,
        kind,
        pos,
        strength: tpl(kind).max_strength,
        morale: 100.0,
        supply: tpl(kind).max_supply,
        path: Vec::new(),
        bombard_target: None,
        move_progress: 0,
        move_required: 0,
        attack_penalty: 1.0,
        entrench: 0,
        dug_ticks: 0,
        still: 0,
    }
}

fn world(units: Vec<Unit>) -> World {
    let mut w = World::from_units(GameMode::Ext, 60, 40, 0, 1, units, 1, 2);
    w.ai_external = true;
    w
}

#[test]
fn moving_artillery_does_not_fire_and_firing_artillery_does_not_move() {
    let a = offset_to_axial(20, 20);
    let e = offset_to_axial(25, 20);
    let mut gun = unit("b-art", Faction::Blue, UnitKind::Artillery, a);
    let away = a.neighbors()[3];
    gun.path = vec![away, away.neighbors()[3]];
    gun.move_required = HEX_MOVE_COST;
    let mut w = world(vec![gun, unit("r1", Faction::Red, UnitKind::Infantry, e)]);
    for _ in 0..3 {
        w.advance();
    }
    let r = w.units.iter().find(|u| u.id == "r1").unwrap();
    assert_eq!(r.strength, INFANTRY.max_strength, "行军中的炮兵不该开炮");

    // 炮击命令：清掉路线、原地开炮
    let mut w = world(vec![unit("b-art", Faction::Blue, UnitKind::Artillery, a), unit("r1", Faction::Red, UnitKind::Infantry, e)]);
    w.units[0].path = vec![away];
    w.units[0].move_required = HEX_MOVE_COST;
    w.apply_orders(Faction::Blue, &[Order { unit: "b-art".into(), bombard: Some(e), ..Default::default() }]);
    w.advance();
    assert_eq!(w.units[0].pos, a, "开炮的炮兵不该移动");
    assert!(w.units[0].path.is_empty());
    assert!(w.units.iter().find(|u| u.id == "r1").unwrap().strength < INFANTRY.max_strength, "应该打中");
}
