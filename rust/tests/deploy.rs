//! 展开：停满 4 回合自动展开；展开的步兵有控制区、直射使目标减速、挨炮伤害 ×0.7。
use project571_rs::engine::*;

fn unit(id: &str, faction: Faction, kind: UnitKind, pos: Axial, strength: f64, still: i32) -> Unit {
    Unit {
        id: id.into(),
        name: id.into(),
        faction,
        kind,
        pos,
        strength,
        morale: 100.0,
        supply: tpl(kind).max_supply,
        path: vec![],
        bombard_target: None,
        move_progress: 0,
        move_required: 0,
        attack_penalty: 1.0,
        entrench: 0,
        dug_ticks: 0,
        still,
    }
}

fn world(units: Vec<Unit>) -> World {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead);
    w.disable_variance = true;
    w.ai_external = true;
    w.units = units;
    // 远处各放一个不动的连，免得一方没人直接判负
    w.units.push(unit("b-far", Faction::Blue, UnitKind::Infantry, offset_to_axial(2, 2), 100.0, 0));
    w.units.push(unit("r-far", Faction::Red, UnitKind::Infantry, offset_to_axial(89, 61), 100.0, 0));
    w
}

fn go(w: &mut World, f: Faction, id: &str, to: Axial) {
    let rej = w.apply_orders(f, &[Order { unit: id.into(), move_to: Some(to), ..Default::default() }]);
    assert!(rej.is_empty(), "{rej:?}");
}

#[test]
fn standing_still_for_four_ticks_deploys() {
    let mut w = world(vec![unit("b", Faction::Blue, UnitKind::Infantry, offset_to_axial(20, 30), 100.0, 0)]);
    for t in 1..=DEPLOY_TICKS {
        w.advance();
        assert_eq!(w.units[0].deployed(), t >= DEPLOY_TICKS, "第 {t} 回合");
    }
    go(&mut w, Faction::Blue, "b", offset_to_axial(25, 30));
    assert!(!w.units[0].deployed(), "一动就变回行军");
}

/// 敌军贴着展开的连横着挪一格（控制区格 → 控制区格）要 12 点行军进度，步兵 4 回合；没有展开的连挡着只要 2 回合。
#[test]
fn moving_inside_zone_of_control_costs_double() {
    let ticks = |blue_still: i32| {
        let b = offset_to_axial(40, 30);
        let (n1, n2) = (Axial { q: b.q + 1, r: b.r }, Axial { q: b.q + 1, r: b.r - 1 });
        let mut w = world(vec![
            unit("b", Faction::Blue, UnitKind::Infantry, b, 100.0, blue_still),
            unit("r", Faction::Red, UnitKind::Infantry, n1, 100.0, 0),
        ]);
        go(&mut w, Faction::Red, "r", n2);
        for t in 1..20 {
            w.advance();
            if w.units.iter().find(|u| u.id == "r").unwrap().pos == n2 {
                return t;
            }
        }
        99
    };
    assert_eq!(ticks(100), 4, "展开的连：控制区里横挪要 4 回合");
    assert_eq!(ticks(-100), 2, "没展开的连：没有控制区，照常 2 回合");
}

#[test]
fn deployed_infantry_fire_slows_target() {
    let progress = |blue_still: i32| {
        let b = offset_to_axial(40, 30);
        let r = offset_to_axial(42, 30);
        assert_eq!(hex_distance(b, r), 2);
        let mut w = world(vec![
            unit("b", Faction::Blue, UnitKind::Infantry, b, 100.0, blue_still),
            unit("r", Faction::Red, UnitKind::Infantry, r, 100.0, 0),
        ]);
        go(&mut w, Faction::Red, "r", offset_to_axial(46, 30));
        w.advance();
        w.units.iter().find(|u| u.id == "r").unwrap().move_progress
    };
    assert_eq!(progress(100), 2, "挨展开步兵的直射：步兵速度 3→2");
    assert_eq!(progress(-100), 3, "挨行军中步兵的直射：不减速");
}

#[test]
fn deployed_units_take_less_artillery_damage() {
    let loss = |red_still: i32| {
        let mut w = world(vec![
            unit("a", Faction::Blue, UnitKind::Artillery, offset_to_axial(30, 30), 20.0, 0),
            unit("r", Faction::Red, UnitKind::Infantry, offset_to_axial(35, 30), 100.0, red_still),
        ]);
        let rej = w.apply_orders(Faction::Blue, &[Order { unit: "a".into(), bombard: Some(offset_to_axial(35, 30)), ..Default::default() }]);
        assert!(rej.is_empty(), "{rej:?}");
        w.advance();
        100.0 - w.units.iter().find(|u| u.id == "r").unwrap().strength
    };
    let (open, deployed) = (loss(-100), loss(100));
    // 两种情况守方这一回合都挖出 1 点工事，比值只差展开这一项
    assert!((deployed / open - DEPLOYED_ART_FACTOR).abs() < 1e-9, "展开 {deployed} / 未展开 {open}");
}
