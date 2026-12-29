//! 战争迷雾与攻占大本营。
use project571_rs::arena::observe;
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

#[test]
fn fog_hides_enemies_beyond_vision() {
    // 开局双方相距很远：谁也看不见对方
    let w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1, 2);
    for me in [Faction::Blue, Faction::Red] {
        let obs = observe(&w, me, Vec::new());
        assert!(obs.units.iter().all(|u| u.faction == me), "开局不应看见任何敌军");
        assert_eq!(obs.units.len(), 119, "己方 80 步兵 + 20 炮兵 + 4 骑兵 + 15 运输队");
    }
    // 视野边界：恰好 10 格可见，11 格不可见
    let (cols, rows) = (60, 40);
    let me = offset_to_axial(10, 20);
    let near = offset_to_axial(20, 20);
    let far = offset_to_axial(21, 20);
    assert_eq!(hex_distance(me, near), VISION_RANGE);
    assert_eq!(hex_distance(me, far), VISION_RANGE + 1);
    let units = vec![
        unit("b1", Faction::Blue, UnitKind::Infantry, me),
        unit("r1", Faction::Red, UnitKind::Infantry, near),
        unit("r2", Faction::Red, UnitKind::Infantry, far),
    ];
    let w = World::from_units(GameMode::Ext, cols, rows, 0, 1, units, 1, 2);
    let ids: Vec<String> = observe(&w, Faction::Blue, Vec::new()).units.into_iter().map(|u| u.id).collect();
    assert!(ids.contains(&"r1".to_string()));
    assert!(!ids.contains(&"r2".to_string()));
}

#[test]
fn entering_enemy_hq_wins() {
    let (cols, rows) = (92, 64);
    let hq_red = headquarters(cols, rows, Faction::Red);
    let hq_blue = headquarters(cols, rows, Faction::Blue);
    // 大本营关于地图中心对称
    let (bc, br) = axial_to_offset(hq_blue);
    let (rc, rr) = axial_to_offset(hq_red);
    assert_eq!((bc + rc, br + rr), (cols - 1, rows - 1));

    let start = hq_red.neighbors()[3];
    let mut raider = unit("b1", Faction::Blue, UnitKind::Infantry, start);
    raider.path = vec![hq_red];
    raider.move_required = HEX_MOVE_COST;
    raider.move_progress = HEX_MOVE_COST - 1;
    let units = vec![raider, unit("r1", Faction::Red, UnitKind::Infantry, offset_to_axial(40, 30))];
    let mut w = World::from_units(GameMode::Ext, cols, rows, 0, 1, units, 1, 2);
    w.ai_external = true;
    // 开进去还不算赢：要连续守满 HQ_HOLD_TICKS 回合（6 小时）
    w.advance();
    assert_eq!(w.units[0].pos, hq_red, "应已开进红方大本营");
    assert_eq!(w.winner, None);
    for _ in 1..HQ_HOLD_TICKS - 1 {
        w.advance();
    }
    assert_eq!(w.winner, None, "还差 1 回合");
    w.advance();
    assert_eq!(w.winner, Some(Faction::Blue));
    assert_eq!(w.tick, HQ_HOLD_TICKS);
    assert!(w.win_reason.contains("大本营"), "{}", w.win_reason);
}

#[test]
fn leaving_enemy_hq_resets_the_hold() {
    let (cols, rows) = (92, 64);
    let hq_red = headquarters(cols, rows, Faction::Red);
    let units = vec![unit("b1", Faction::Blue, UnitKind::Infantry, hq_red), unit("r1", Faction::Red, UnitKind::Infantry, offset_to_axial(40, 30))];
    let mut w = World::from_units(GameMode::Ext, cols, rows, 0, 1, units, 1, 2);
    w.ai_external = true;
    for _ in 0..HQ_HOLD_TICKS - 10 {
        w.advance();
    }
    // 撤出一回合：计时清零
    w.units[0].path = vec![hq_red.neighbors()[3]];
    w.units[0].move_required = HEX_MOVE_COST;
    w.units[0].move_progress = HEX_MOVE_COST - 1;
    w.advance();
    assert_eq!(w.hq_hold[0], 0);
    w.units[0].path = vec![hq_red];
    w.units[0].move_progress = HEX_MOVE_COST - 1;
    w.advance();
    for _ in 0..20 {
        w.advance();
    }
    assert_eq!(w.winner, None, "重新开进去要从头再守 6 小时");
}
