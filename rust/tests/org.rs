//! 组织度：挨打掉组织度、不交战时恢复、低组织度不能进攻、归零溃退、被围投降。
use project571_rs::engine::*;

fn unit(id: &str, faction: Faction, pos: Axial) -> Unit {
    Unit { id: id.into(), name: id.into(), faction, kind: UnitKind::Infantry, pos, strength: 100.0, morale: INFANTRY.max_morale, supply: INFANTRY.max_supply, path: vec![], bombard_target: None, move_progress: 0, move_required: 0, attack_penalty: 1.0, entrench: 0, dug_ticks: 0, still: 0 }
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

/// 掉多少兵力就扣多少组织度
fn org_matches_loss(u: &Unit) {
    let lost_org = tpl(u.kind).max_morale - u.morale;
    let lost_str = tpl(u.kind).max_strength - u.strength;
    assert!(lost_str > 0.0, "{} 没挨打", u.id);
    assert!((lost_org - lost_str).abs() < 1e-9, "{}：掉兵力 {} 掉组织度 {}", u.id, lost_str, lost_org);
}

#[test]
fn org_caps_are_one_fifth_and_half() {
    assert_eq!(INFANTRY.max_morale, 20.0);
    assert_eq!(ARTILLERY.max_morale, 10.0);
    let w = World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead);
    assert!(w.units.iter().all(|u| u.morale == tpl(u.kind).max_morale));
}

#[test]
fn org_drops_as_much_as_strength() {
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
    gun.morale = ARTILLERY.max_morale;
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
    get_mut(&mut w, "still").morale = 10.0;
    get_mut(&mut w, "walk").morale = 10.0;
    assert!(w.apply_orders(Faction::Blue, &[Order { unit: "walk".into(), move_to: Some(offset_to_axial(10, 40)), ..Default::default() }]).is_empty());
    w.advance();
    // 步兵：每回合恢复上限的 1.5% = 0.3，行军中减半
    assert!((get(&w, "still").unwrap().morale - 10.3).abs() < 1e-9);
    assert!((get(&w, "walk").unwrap().morale - 10.15).abs() < 1e-9);
    get_mut(&mut w, "still").morale = 19.9;
    w.advance();
    assert_eq!(get(&w, "still").unwrap().morale, 20.0);
}

#[test]
fn low_org_cannot_start_attack() {
    let mut w = duel();
    let (a, d) = (offset_to_axial(40, 30), offset_to_axial(41, 30));
    w.units.push(unit("b", Faction::Blue, a));
    w.units.push(unit("r", Faction::Red, d));
    get_mut(&mut w, "b").morale = 5.9; // 步兵门槛：上限 20 的 30% = 6
    attack(&mut w, Faction::Blue, "b", d);
    w.advance();
    assert_eq!(get(&w, "r").unwrap().strength, 100.0);
    assert_eq!(get(&w, "b").unwrap().pos, a);
}

/// 蓝 b 组织度只剩 0.2，被相邻红 r 进攻：这回合就溃退
fn broken_b() -> (World, Axial, Axial) {
    let mut w = duel();
    let (a, d) = (offset_to_axial(40, 30), offset_to_axial(41, 30));
    w.units.push(unit("b", Faction::Blue, a));
    w.units.push(unit("r", Faction::Red, d));
    get_mut(&mut w, "b").morale = 0.2;
    attack(&mut w, Faction::Red, "r", a);
    w.advance();
    (w, a, d)
}

#[test]
fn zero_org_routes_away_from_enemy() {
    let (w, _, d) = broken_b();
    assert!(w.is_routing("b"));
    assert_eq!(w.routs[0], 1);
    let b = get(&w, "b").unwrap();
    let last = *b.path.last().expect("溃退要有撤退路线");
    assert!(hex_distance(last, d) > ROUT_SAFE, "撤退终点离敌 {}", hex_distance(last, d));
}

#[test]
fn routing_unit_rejects_orders() {
    let (mut w, _, _) = broken_b();
    let rej = w.apply_orders(Faction::Blue, &[Order { unit: "b".into(), hold: true, ..Default::default() }]);
    assert!(rej.iter().any(|s| s.contains("溃退")), "{rej:?}");
}

#[test]
fn routing_unit_moves_even_when_attacked() {
    let (mut w, a, _) = broken_b();
    for _ in 0..6 {
        if let (Some(b), Some(r)) = (get(&w, "b"), get(&w, "r")) {
            if hex_distance(b.pos, r.pos) == 1 {
                let to = b.pos;
                get_mut(&mut w, "r").morale = INFANTRY.max_morale;
                attack(&mut w, Faction::Red, "r", to);
            }
        }
        w.advance();
    }
    let b = get(&w, "b").expect("这个场景里 b 不该被打光（6 回合单连进攻伤害有限）");
    assert_ne!(b.pos, a, "溃退的连 6 回合都没挪窝");
}

#[test]
fn routing_artillery_stops_firing() {
    let mut w = duel();
    let b = offset_to_axial(40, 30);
    w.units.push(unit("b", Faction::Blue, b));
    let mut gun = unit("g", Faction::Red, offset_to_axial(45, 30)); // 5 格：已在 ROUT_SAFE 之外，不用再撤
    gun.kind = UnitKind::Artillery;
    gun.strength = ARTILLERY.max_strength;
    gun.morale = 0.0;
    w.units.push(gun);
    w.routing.insert("g".into());
    w.advance();
    assert_eq!(get(&w, "b").unwrap().strength, 100.0);
}

#[test]
fn encircled_routing_unit_surrenders() {
    let mut w = duel();
    let c = offset_to_axial(40, 30);
    w.units.push(unit("b", Faction::Blue, c));
    get_mut(&mut w, "b").morale = 0.2;
    for (k, n) in c.neighbors().iter().enumerate() {
        w.units.push(unit(&format!("r{k}"), Faction::Red, *n));
    }
    attack(&mut w, Faction::Red, "r0", c);
    w.advance();
    assert!(get(&w, "b").is_none());
    assert_eq!(w.surrendered[0], 1);
    assert_eq!(w.blue_lost, 1);
    assert!(w.logs.iter().any(|l| l.contains("投降")), "{:?}", w.logs);
}

#[test]
fn rallies_when_safe() {
    let mut w = duel();
    w.units.push(unit("c1", Faction::Blue, offset_to_axial(10, 10)));
    w.units.push(unit("c2", Faction::Blue, offset_to_axial(10, 20)));
    get_mut(&mut w, "c1").morale = 6.0; // 归队门槛：上限 20 的 30%
    get_mut(&mut w, "c2").morale = 5.9;
    w.routing.insert("c1".into());
    w.routing.insert("c2".into());
    w.advance();
    assert!(!w.is_routing("c1"));
    assert!(get(&w, "c1").unwrap().path.is_empty());
    assert!(w.is_routing("c2"));
}

#[test]
fn destroyed_unit_is_not_counted_as_rout() {
    let mut w = duel();
    let (a, d) = (offset_to_axial(40, 30), offset_to_axial(41, 30));
    w.units.push(unit("b", Faction::Blue, a));
    w.units.push(unit("r", Faction::Red, d));
    get_mut(&mut w, "b").strength = 0.1;
    get_mut(&mut w, "b").morale = 0.2;
    attack(&mut w, Faction::Red, "r", a);
    w.advance();
    assert!(get(&w, "b").is_none());
    assert_eq!(w.routs[0], 0);
    assert_eq!(w.surrendered[0], 0);
    assert_eq!(w.blue_lost, 1);
}

#[test]
fn rout_at_map_edge_does_not_panic() {
    let mut w = duel();
    let (a, d) = (offset_to_axial(0, 0), offset_to_axial(1, 0));
    w.units.push(unit("b", Faction::Blue, a));
    w.units.push(unit("r", Faction::Red, d));
    get_mut(&mut w, "b").morale = 0.2;
    attack(&mut w, Faction::Red, "r", a);
    for _ in 0..3 {
        w.advance();
    }
    assert!(w.is_routing("b") || w.surrendered[0] == 1);
}

/// 引擎内置 AI（不走 apply_orders，直接改路线）不能把溃退的连钉在原地
#[test]
fn builtin_ai_does_not_freeze_routing_unit() {
    let mut w = World::new_battle(GameMode::Eve, Doctrine::Spearhead, Doctrine::Spearhead);
    w.disable_variance = true;
    let (a, d) = (offset_to_axial(26, 30), offset_to_axial(27, 30));
    w.units = vec![unit("b-far", Faction::Blue, offset_to_axial(2, 2)), unit("r-far", Faction::Red, offset_to_axial(60, 50))];
    w.units.push(unit("r", Faction::Red, a));
    w.units.push(unit("b", Faction::Blue, d));
    get_mut(&mut w, "r").morale = 0.0;
    w.routing.insert("r".into());
    for _ in 0..10 {
        w.advance();
    }
    if let Some(r) = get(&w, "r") {
        assert_ne!(r.pos, a, "内置 AI 每回合改写路线，溃退的连 10 回合没动");
    }
}

/// 组织度不会高于兵种上限（旧代码里手写 morale: 100 的连也按上限算）
#[test]
fn org_is_clamped_to_cap() {
    let mut w = duel();
    w.units.push(unit("c", Faction::Blue, offset_to_axial(10, 10)));
    get_mut(&mut w, "c").morale = 100.0;
    w.advance();
    assert_eq!(get(&w, "c").unwrap().morale, INFANTRY.max_morale);
}

/// 溃退的连撤到安全处也不停，一直往己方大本营跑
#[test]
fn routing_unit_keeps_running_to_hq() {
    let mut w = duel();
    let c = offset_to_axial(40, 30);
    w.units.push(unit("b", Faction::Blue, c));
    get_mut(&mut w, "b").morale = 0.0;
    w.routing.insert("b".into());
    w.advance();
    let hq = headquarters(w.cols, w.rows, Faction::Blue);
    let b = get(&w, "b").unwrap();
    assert_eq!(b.path.last(), Some(&hq), "安全处的溃退连也该继续往大本营跑");
}

/// 溃退的连移动速度是原来的 1.5 倍：步兵 4 回合走 3 格（平时 2 格）
#[test]
fn routing_moves_one_and_a_half_times_faster() {
    let mut w = duel();
    let c = offset_to_axial(40, 30);
    w.units.push(unit("b", Faction::Blue, c));
    get_mut(&mut w, "b").morale = 0.0;
    w.routing.insert("b".into());
    for _ in 0..4 {
        w.advance();
    }
    assert_eq!(hex_distance(get(&w, "b").unwrap().pos, c), 3);
    assert_eq!(rout_speed(UnitKind::Artillery, 1), 3);
    assert_eq!(rout_speed(UnitKind::Infantry, 1) + rout_speed(UnitKind::Infantry, 2), 9);
    assert_eq!(rout_speed(UnitKind::Cavalry, 1), 9);
}

/// 骑兵溃退也是 1.5 倍：平时 4 回合 4 格，溃退 4 回合 6 格（有的回合走 2 格）
#[test]
fn routing_cavalry_outruns_normal_cavalry() {
    let c = offset_to_axial(40, 30);
    let run = |routing: bool| {
        let mut w = duel();
        let mut u = unit("b", Faction::Blue, c);
        u.kind = UnitKind::Cavalry;
        u.supply = CAVALRY.max_supply;
        w.units.push(u);
        if routing {
            get_mut(&mut w, "b").morale = 0.0;
            w.routing.insert("b".into());
        } else {
            let hq = headquarters(w.cols, w.rows, Faction::Blue);
            assert!(w.apply_orders(Faction::Blue, &[Order { unit: "b".into(), move_to: Some(hq), ..Default::default() }]).is_empty());
        }
        let mut last = c;
        let mut steps = vec![];
        for _ in 0..4 {
            w.advance();
            let p = get(&w, "b").unwrap().pos;
            steps.push(hex_distance(last, p));
            last = p;
        }
        (hex_distance(last, c), steps)
    };
    assert_eq!(run(false), (4, vec![1, 1, 1, 1]));
    assert_eq!(run(true), (6, vec![1, 2, 1, 2]));
}

/// 溃退的安全距离改成 1 以后，运输队照样只躲 2 格以内的敌人
#[test]
fn transports_only_flee_from_close_enemies() {
    let goal = |foe_row: i32| {
        let mut w = duel();
        w.units.push(unit("b", Faction::Blue, offset_to_axial(30, 20)));
        w.units.push(unit("t", Faction::Blue, offset_to_axial(20, 20)));
        w.units.push(unit("r", Faction::Red, offset_to_axial(20, foe_row)));
        get_mut(&mut w, "b").supply = 10.0;
        let t = get_mut(&mut w, "t");
        t.kind = UnitKind::Transport;
        t.supply = 100.0;
        w.advance();
        get(&w, "t").unwrap().path.last().copied()
    };
    assert_eq!(goal(16), Some(offset_to_axial(30, 20)), "敌人在 4 格外，该去送货");
    assert_ne!(goal(18), Some(offset_to_axial(30, 20)), "敌人在 2 格内，该躲");
}

/// 不挨着敌人就能归队；挨着就继续跑
#[test]
fn rallies_two_hexes_from_the_enemy() {
    let routing = |foe_col: i32| {
        let mut w = duel();
        w.units.push(unit("c", Faction::Blue, offset_to_axial(20, 20)));
        w.units.push(unit("r", Faction::Red, offset_to_axial(foe_col, 20)));
        w.routing.insert("c".into());
        w.advance();
        w.is_routing("c")
    };
    assert!(!routing(22));
    assert!(routing(21));
}
