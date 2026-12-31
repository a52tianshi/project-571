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
        assert_eq!((n(UnitKind::Infantry), n(UnitKind::Artillery), n(UnitKind::Cavalry), n(UnitKind::Transport)), (80, 20, 4, 15), "{f:?}");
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

fn per_tick(per_hour: f64) -> f64 {
    per_hour * SECONDS_PER_TICK as f64 / 3600.0
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn supply_factor_table() {
    for (s, want) in [(100.0, 1.0), (50.0, 1.0), (40.0, 0.85), (20.0, 0.55), (0.0, 0.25)] {
        assert!(close(supply_factor(s, 100.0), want), "s={s}: {}", supply_factor(s, 100.0));
    }
    assert_eq!(supply_factor(0.0, 0.0), 1.0);
}

#[test]
fn consumption_per_tick_by_state() {
    let mut w = duel();
    w.units.push(unit("rest", Faction::Blue, offset_to_axial(10, 10)));
    w.units.push(unit("walk", Faction::Blue, offset_to_axial(10, 20)));
    let mut gun = unit_of("gun", Faction::Blue, UnitKind::Artillery, offset_to_axial(30, 40));
    gun.still = DEPLOY_TICKS;
    w.units.push(gun);
    w.units.push(unit("tgt", Faction::Red, offset_to_axial(35, 40)));
    w.units.push(unit("att", Faction::Blue, offset_to_axial(40, 10)));
    w.units.push(unit("def", Faction::Red, offset_to_axial(41, 10)));
    w.units.push(unit_of("trn", Faction::Blue, UnitKind::Transport, offset_to_axial(4, 40)));
    let orders = vec![
        Order { unit: "walk".into(), move_to: Some(offset_to_axial(10, 40)), ..Default::default() },
        Order { unit: "gun".into(), bombard: Some(offset_to_axial(35, 40)), ..Default::default() },
        Order { unit: "att".into(), path: Some(vec![offset_to_axial(41, 10)]), ..Default::default() },
    ];
    assert!(w.apply_orders(Faction::Blue, &orders).is_empty());
    w.advance();
    let sup = |id: &str| get(&w, id).unwrap().supply;
    assert!(close(sup("rest"), 100.0 - per_tick(1.0)), "静止 {}", sup("rest"));
    assert!(close(sup("walk"), 100.0 - per_tick(2.0)), "行军 {}", sup("walk"));
    assert!(close(sup("gun"), 500.0 - per_tick(100.0)), "炮击 {}", sup("gun"));
    assert!(close(sup("att"), 100.0 - per_tick(15.0)), "近战攻方 {}", sup("att"));
    assert!(close(sup("def"), 100.0 - per_tick(15.0)), "近战守方 {}", sup("def"));
    assert!(close(sup("tgt"), 100.0 - per_tick(5.0)), "挨炮 {}", sup("tgt"));
    assert_eq!(sup("trn"), 500.0);
}

/// 一对一近战、补给 20（攻击 ×0.55）：18×0.55=9.9 对防御 24 → max(1.5, 9.9×0.14)×0.15 = 0.225
#[test]
fn low_supply_cuts_attack() {
    let mut w = duel();
    let (a, d) = (offset_to_axial(40, 30), offset_to_axial(41, 30));
    w.units.push(unit("b", Faction::Blue, a));
    w.units.push(unit("r", Faction::Red, d));
    get_mut(&mut w, "b").supply = 20.0;
    assert!(w.apply_orders(Faction::Blue, &[Order { unit: "b".into(), path: Some(vec![d]), ..Default::default() }]).is_empty());
    w.advance();
    let lost = 100.0 - get(&w, "r").unwrap().strength;
    assert!((lost - 0.225).abs() < 1e-6, "守方掉 {lost}");
}

#[test]
fn supply_never_negative_and_attack_floor() {
    let mut w = duel();
    let (a, d) = (offset_to_axial(40, 30), offset_to_axial(41, 30));
    w.units.push(unit("b", Faction::Blue, a));
    w.units.push(unit("r", Faction::Red, d));
    get_mut(&mut w, "b").supply = 0.01;
    assert!(w.apply_orders(Faction::Blue, &[Order { unit: "b".into(), path: Some(vec![d]), ..Default::default() }]).is_empty());
    w.advance();
    assert_eq!(get(&w, "b").unwrap().supply, 0.0);
    assert!(close(supply_factor(0.0, 100.0), SUPPLY_MIN_ATTACK));
}

#[test]
fn transport_is_not_lead_defender() {
    let mut w = duel();
    let (a, d) = (offset_to_axial(40, 30), offset_to_axial(41, 30));
    let mut inf = unit("i", Faction::Blue, a);
    inf.strength = 50.0;
    w.units.push(inf);
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, a));
    w.units.push(unit("r", Faction::Red, d));
    assert!(w.apply_orders(Faction::Red, &[Order { unit: "r".into(), path: Some(vec![a]), ..Default::default() }]).is_empty());
    w.advance();
    assert!(get(&w, "i").unwrap().strength < 50.0, "步兵该当主守军");
    assert_eq!(get(&w, "t").unwrap().strength, 100.0, "运输队不该挨近战");
}

#[test]
fn transport_never_routs() {
    let mut w = duel();
    let (a, d) = (offset_to_axial(40, 30), offset_to_axial(41, 30));
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, a));
    w.units.push(unit("r", Faction::Red, d));
    assert!(w.apply_orders(Faction::Red, &[Order { unit: "r".into(), path: Some(vec![a]), ..Default::default() }]).is_empty());
    w.advance();
    let t = get(&w, "t").unwrap();
    assert!(t.strength < 100.0);
    assert!(!w.is_routing("t"));
    assert_eq!(t.morale, 0.0);
}

fn hq_blue(w: &World) -> Axial {
    headquarters(w.cols, w.rows, Faction::Blue)
}

#[test]
fn transport_refills_at_hq() {
    let mut w = duel();
    let hq = hq_blue(&w);
    let mut t = unit_of("t", Faction::Blue, UnitKind::Transport, hq);
    t.supply = 0.0;
    w.units.push(t);
    w.advance();
    assert_eq!(get(&w, "t").unwrap().supply, TRANSPORT.max_supply);
}

#[test]
fn transport_delivers_to_needy_unit() {
    let mut w = duel();
    let hq = hq_blue(&w);
    let (hc, hr) = axial_to_offset(hq);
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, hq));
    w.units.push(unit("i", Faction::Blue, offset_to_axial(hc + 6, hr)));
    get_mut(&mut w, "i").supply = 10.0;
    let mut best = 0.0f64;
    for _ in 0..30 {
        w.advance();
        best = best.max(get(&w, "i").unwrap().supply);
    }
    assert!(best >= 99.0, "补给最多只到 {best}");
    assert!(get(&w, "t").unwrap().supply < TRANSPORT.max_supply || best >= 99.0);
}

#[test]
fn one_transport_per_target() {
    let mut w = duel();
    let hq = hq_blue(&w);
    let (hc, hr) = axial_to_offset(hq);
    w.units.push(unit_of("t1", Faction::Blue, UnitKind::Transport, hq));
    w.units.push(unit_of("t2", Faction::Blue, UnitKind::Transport, hq));
    w.units.push(unit("i", Faction::Blue, offset_to_axial(hc + 8, hr)));
    get_mut(&mut w, "i").supply = 10.0;
    w.advance();
    assert_eq!(w.transport_target.values().filter(|v| v.as_str() == "i").count(), 1);
}

#[test]
fn transport_flees_when_attacked() {
    let mut w = duel();
    let (a, d) = (offset_to_axial(40, 30), offset_to_axial(41, 30));
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, a));
    w.units.push(unit("r", Faction::Red, d));
    for _ in 0..4 {
        if let (Some(t), Some(r)) = (get(&w, "t"), get(&w, "r")) {
            if hex_distance(t.pos, r.pos) == 1 {
                let to = t.pos;
                assert!(w.apply_orders(Faction::Red, &[Order { unit: "r".into(), path: Some(vec![to]), ..Default::default() }]).is_empty());
            }
        }
        w.advance();
    }
    if let Some(t) = get(&w, "t") {
        assert_ne!(t.pos, a, "运输队被贴上 4 回合没跑");
        assert!(hex_distance(t.pos, get(&w, "r").unwrap().pos) > 1);
    }
}

fn order(unit: &str) -> Order {
    Order { unit: unit.into(), ..Default::default() }
}

/// 点名送货：送给指挥官指定的连（哪怕别的连更缺），送到就交回自动
#[test]
fn commander_names_who_gets_the_supplies() {
    let mut w = duel();
    let a = offset_to_axial(20, 20);
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, a));
    for (id, c, s) in [("dry", 26, 0.0), ("pick", 14, 60.0)] {
        let mut u = unit(id, Faction::Blue, offset_to_axial(c, 20));
        u.supply = s;
        w.units.push(u);
    }
    assert!(w.apply_orders(Faction::Blue, &[Order { deliver: Some("pick".into()), ..order("t") }]).is_empty());
    for _ in 0..9 {
        w.advance();
    }
    assert!(get(&w, "pick").unwrap().supply > 90.0);
    assert!(get(&w, "dry").unwrap().supply < 1.0);
    assert!(w.hauls.is_empty(), "送到就交回自动");
    for _ in 0..20 {
        w.advance();
    }
    assert!(get(&w, "dry").unwrap().supply > 90.0, "接着自动去送最缺的");
}

/// 走哪条路、停在哪也听指挥
#[test]
fn commander_picks_the_road_and_the_stop() {
    let mut w = duel();
    let a = offset_to_axial(20, 20);
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, a));
    let mut dry = unit("dry", Faction::Blue, offset_to_axial(24, 20));
    dry.supply = 0.0;
    w.units.push(dry);
    // 先绕到北边两格再去送
    let up = a.neighbors()[2];
    let road = vec![up, up.neighbors()[2]];
    assert!(w.apply_orders(Faction::Blue, &[Order { deliver: Some("dry".into()), path: Some(road.clone()), ..order("t") }]).is_empty());
    let mut seen = Vec::new();
    for _ in 0..16 {
        w.advance();
        seen.push(get(&w, "t").unwrap().pos);
    }
    assert!(seen.contains(&road[1]), "没走指定的路：{seen:?}");
    assert!(get(&w, "dry").unwrap().supply > 90.0);
    // 停在指定的格子，有人缺补给也不动
    let stop = offset_to_axial(18, 22);
    get_mut(&mut w, "dry").supply = 0.0;
    get_mut(&mut w, "t").supply = 100.0;
    assert!(w.apply_orders(Faction::Blue, &[Order { move_to: Some(stop), ..order("t") }]).is_empty());
    for _ in 0..15 {
        w.advance();
    }
    assert_eq!(get(&w, "t").unwrap().pos, stop);
    // 交回自动就去送
    assert!(w.apply_orders(Faction::Blue, &[Order { deliver: Some(String::new()), ..order("t") }]).is_empty());
    for _ in 0..16 {
        w.advance();
    }
    assert!(get(&w, "dry").unwrap().supply > 90.0);
}

#[test]
fn transport_rejects_what_it_cannot_do() {
    let mut w = duel();
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, offset_to_axial(10, 10)));
    for bad in [
        Order { dig: Some(0), ..order("t") },
        Order { bombard: Some(offset_to_axial(15, 10)), ..order("t") },
        Order { deliver: Some("r-far".into()), ..order("t") },
        Order { deliver: Some("t".into()), ..order("t") },
        Order { deliver: Some("b-far".into()), ..order("b-far") },
        order("t"),
    ] {
        assert_eq!(w.apply_orders(Faction::Blue, &[bad.clone()]).len(), 1, "{bad:?}");
    }
    assert!(w.hauls.is_empty());
}

/// 一圈运输队围不住溃退的连，也拦不下它回家
#[test]
fn transports_cannot_encircle_or_block_a_rout() {
    let mut w = duel();
    let a = offset_to_axial(30, 20);
    let mut b = unit("b", Faction::Blue, a);
    b.morale = 0.0;
    b.strength = 60.0;
    w.units.push(b);
    w.routing.insert("b".into());
    for (k, p) in a.neighbors().into_iter().enumerate() {
        w.units.push(unit_of(&format!("rt{k}"), Faction::Red, UnitKind::Transport, p));
        assert!(w.apply_orders(Faction::Red, &[Order { hold: true, ..order(&format!("rt{k}")) }]).is_empty());
    }
    for _ in 0..3 {
        w.advance();
    }
    let u = get(&w, "b").expect("被运输队围住不该投降");
    assert_ne!(u.pos, a, "被运输队堵住走不动");
    assert!(w.units.iter().all(|e| e.faction == Faction::Blue || e.pos != u.pos), "两军不能同格");
}

/// 拿运输队填线没用：敌人一靠近它就跑，命令作废
#[test]
fn parked_transports_run_from_enemies() {
    let mut w = duel();
    let a = offset_to_axial(30, 20);
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, a));
    w.apply_orders(Faction::Blue, &[Order { hold: true, ..order("t") }]);
    w.advance();
    assert_eq!(w.hauls.len(), 1);
    w.units.push(unit("r", Faction::Red, offset_to_axial(32, 20)));
    w.advance();
    w.advance();
    assert!(w.hauls.is_empty());
    assert_ne!(get(&w, "t").unwrap().pos, a);
}

/// 运输队走过不算占领
#[test]
fn transports_do_not_capture_ground() {
    let mut w = duel();
    let a = offset_to_axial(50, 20);
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, a));
    let k = |c: i32| (20 * 68 + c) as usize;
    let before = w.tiles[k(52)].controller;
    assert_eq!(before, Faction::Red);
    w.apply_orders(Faction::Blue, &[Order { move_to: Some(offset_to_axial(54, 20)), ..order("t") }]);
    for _ in 0..6 {
        w.advance();
    }
    assert_eq!(get(&w, "t").unwrap().pos, offset_to_axial(54, 20));
    assert_eq!(w.tiles[k(52)].controller, Faction::Red);
}

#[test]
fn skips_units_not_in_need() {
    let mut w = duel();
    let hq = hq_blue(&w);
    let (hc, hr) = axial_to_offset(hq);
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, hq));
    w.units.push(unit("i", Faction::Blue, offset_to_axial(hc + 4, hr)));
    get_mut(&mut w, "i").supply = 85.0;
    w.advance();
    assert!(!w.transport_target.values().any(|v| v.as_str() == "i"));
}

/// 运输队绝不发起近战；路线上有敌军时改道（不穿过敌占格）
#[test]
fn transport_never_melees_and_reroutes_around_enemy() {
    let mut w = duel();
    let hq = hq_blue(&w);
    let (hc, hr) = axial_to_offset(hq);
    let a = offset_to_axial(hc + 9, hr);
    let mut t = unit_of("t", Faction::Blue, UnitKind::Transport, a);
    t.supply = 0.0;
    w.units.push(t);
    w.advance(); // 定好回大本营的路线
    let path = get(&w, "t").unwrap().path.clone();
    let block = path[2];
    w.units.push(unit("r", Faction::Red, block));
    for _ in 0..12 {
        w.advance();
        assert_eq!(get(&w, "r").map(|r| r.strength), Some(100.0), "运输队不该打红连");
        if let Some(t) = get(&w, "t") {
            assert!(!t.path.contains(&block) || t.path.first() != Some(&block), "运输队还要往敌占格走");
        }
    }
}

/// 目标挨着敌人也照样送（设计文档）
#[test]
fn delivers_to_unit_in_contact() {
    let mut w = duel();
    let hq = hq_blue(&w);
    let (hc, hr) = axial_to_offset(hq);
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, hq));
    let front = offset_to_axial(hc + 8, hr);
    w.units.push(unit("i", Faction::Blue, front));
    get_mut(&mut w, "i").supply = 10.0;
    w.units.push(unit("e", Faction::Red, offset_to_axial(hc + 11, hr)));
    let mut best = 0.0f64;
    for _ in 0..40 {
        w.advance();
        if let Some(i) = get(&w, "i") {
            best = best.max(i.supply);
        }
    }
    assert!(best >= 90.0, "离敌 3 格的连补给最多只到 {best}");
}

/// 内置 AI（不走 apply_orders）不能把运输队的路线改掉、钉住
#[test]
fn builtin_ai_does_not_freeze_transport() {
    let mut w = World::new_battle(GameMode::Eve, Doctrine::Spearhead, Doctrine::Spearhead);
    w.disable_variance = true;
    let (a, d) = (offset_to_axial(41, 30), offset_to_axial(42, 30));
    w.units = vec![unit("b-far", Faction::Blue, offset_to_axial(2, 2)), unit("r-far", Faction::Red, offset_to_axial(65, 53))];
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, a));
    w.units.push(unit("r", Faction::Red, d));
    for _ in 0..16 {
        w.advance();
    }
    if let Some(t) = get(&w, "t") {
        assert_ne!(t.pos, a, "运输队 10 回合没离开");
    }
}

/// 运输队不当肉盾：没事做的运输队不待在大本营那一格；3 个步兵连能攻进只有运输队的大本营
#[test]
fn idle_transports_do_not_shield_hq() {
    let mut w = duel();
    let hq = hq_blue(&w);
    for k in 0..20 {
        w.units.push(unit_of(&format!("t{k}"), Faction::Blue, UnitKind::Transport, hq));
    }
    w.advance();
    w.advance();
    assert!(w.units.iter().filter(|u| u.kind == UnitKind::Transport && u.pos == hq).count() == 0, "满载闲着的运输队还挤在大本营");
    let (hc, hr) = axial_to_offset(hq);
    for (k, dc) in [3, 4, 5].iter().enumerate() {
        w.units.push(unit(&format!("r{k}"), Faction::Red, offset_to_axial(hc + dc, hr)));
    }
    let mut entered = false;
    for _ in 0..60 {
        let ids: Vec<String> = w.units.iter().filter(|u| u.faction == Faction::Red && u.id.starts_with('r') && u.id != "r-far").map(|u| u.id.clone()).collect();
        let orders: Vec<Order> = ids.iter().filter(|id| get(&w, id).map_or(false, |u| u.path.last() != Some(&hq))).map(|id| Order { unit: id.clone(), move_to: Some(hq), ..Default::default() }).collect();
        w.apply_orders(Faction::Red, &orders);
        w.advance();
        if w.units.iter().any(|u| u.faction == Faction::Red && u.pos == hq) {
            entered = true;
            break;
        }
    }
    assert!(entered, "3 个步兵连 60 回合攻不进只有运输队守的大本营");
}

/// 部队站在己方大本营或紧挨着的格子里，直接补满补给
#[test]
fn unit_resupplies_at_own_hq() {
    let mut w = duel();
    let hq = hq_blue(&w);
    w.units.push(unit("on", Faction::Blue, hq));
    w.units.push(unit("adj", Faction::Blue, hq.neighbors()[0]));
    let (hc, hr) = axial_to_offset(hq);
    w.units.push(unit("far", Faction::Blue, offset_to_axial(hc + 3, hr)));
    for id in ["on", "adj", "far"] {
        get_mut(&mut w, id).supply = 10.0;
    }
    w.advance();
    assert_eq!(get(&w, "on").unwrap().supply, 100.0);
    assert_eq!(get(&w, "adj").unwrap().supply, 100.0);
    assert!(get(&w, "far").unwrap().supply < 11.0);
}

/// 运输队 = 档位的 15%（四舍五入）
#[test]
fn transports_are_fifteen_percent() {
    for (size, want) in [(20, 3), (50, 8), (100, 15), (250, 38)] {
        let w = World::new_scaled(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, size);
        for f in [Faction::Blue, Faction::Red] {
            let n = w.units.iter().filter(|u| u.faction == f && u.kind == UnitKind::Transport).count();
            assert_eq!(n, want, "{size} 档 {f:?}");
        }
    }
}

/// 运输队的载重和兵力成正比：半残的回大本营只能装一半
#[test]
fn damaged_transport_loads_less() {
    let mut w = duel();
    let hq = hq_blue(&w);
    let mut t = unit_of("t", Faction::Blue, UnitKind::Transport, hq);
    (t.strength, t.supply) = (50.0, 0.0);
    w.units.push(t);
    w.advance();
    assert_eq!(get(&w, "t").unwrap().supply, 250.0);
}

/// 满载时挨打，装不下的货当场丢掉；战斗单位的补给上限不受兵力影响
#[test]
fn transport_loses_cargo_with_strength() {
    let mut w = duel();
    let (a, d) = (offset_to_axial(40, 30), offset_to_axial(41, 30));
    w.units.push(unit_of("t", Faction::Blue, UnitKind::Transport, a));
    w.units.push(unit("r", Faction::Red, d));
    assert!(w.apply_orders(Faction::Red, &[Order { unit: "r".into(), path: Some(vec![a]), ..Default::default() }]).is_empty());
    w.advance();
    let t = get(&w, "t").unwrap();
    assert!(t.strength < 100.0);
    assert!((t.supply - 5.0 * t.strength).abs() < 1e-9, "兵力 {} 却还有 {} 的货", t.strength, t.supply);
    assert_eq!(supply_cap(UnitKind::Infantry, 10.0), INFANTRY.max_supply);
}
