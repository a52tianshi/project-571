//! 战壕（地图属性、有朝向、数值 0～240）：有部队停着就朝敌方向每回合 +1，交战（近战、挨直射或炮击）的回合不挖；
//! 同格共享、换防的连立刻享有；易手不清零；只护正面。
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
fn digging_in_and_leaving() {
    let a = offset_to_axial(10, 20);
    let mut w = world(vec![
        unit("b1", Faction::Blue, UnitKind::Infantry, a),
        unit("r1", Faction::Red, UnitKind::Infantry, offset_to_axial(50, 20)),
    ]);
    for t in 1..=ENTRENCH_MAX + 10 {
        w.advance();
        assert_eq!(w.units[0].entrench, t.min(ENTRENCH_MAX), "第 {t} 回合");
    }
    // 下令移动：当回合即离开战壕
    w.units[0].path = vec![a.neighbors()[0]];
    w.units[0].move_required = HEX_MOVE_COST;
    w.advance();
    assert_eq!(w.units[0].entrench, 0);
}

#[test]
fn trench_reduces_damage() {
    // 同一处三面围攻，守军据壕与否各打一回合，比较守军损失
    let loss = |v: i32| {
        let c = offset_to_axial(30, 20);
        let d = unit("r1", Faction::Red, UnitKind::Infantry, c);
        let mut units = vec![d];
        for (k, n) in c.neighbors().iter().take(3).enumerate() {
            let mut a = unit(&format!("b{k}"), Faction::Blue, UnitKind::Infantry, *n);
            a.path = vec![c];
            a.move_required = HEX_MOVE_COST;
            units.push(a);
        }
        let mut w = world(units);
        w.fortify(c, v); // 四面都挖到 v
        w.advance();
        let r = w.units.iter().find(|u| u.id == "r1").unwrap();
        assert_eq!(r.entrench, v, "挨近战的回合不挖");
        // 结算按每路来袭方向的工事取平均
        let dug = w.tiles.iter().find(|t| t.pos == c).unwrap().dug;
        let mult = c.neighbors().iter().take(3).map(|&n| entrench_factor(trench_from(&dug, hex_dir_toward(c, n).unwrap()))).sum::<f64>() / 3.0;
        (INFANTRY.max_strength - r.strength, mult)
    };
    let (open, m0) = loss(0);
    let base = open / m0; // 完全没有工事时的损失
    for v in [ENTRENCH_MAX / 2, ENTRENCH_MAX] {
        let (got, m) = loss(v);
        assert!((got - base * m).abs() < 1e-6, "工事 {v}：损失 {got}，应为 {}", base * m);
    }
    assert!(loss(ENTRENCH_MAX).0 < loss(ENTRENCH_MAX / 2).0 && loss(ENTRENCH_MAX / 2).0 < open);
    assert!((entrench_factor(ENTRENCH_MAX / 2) - (1.0 - ENTRENCH_REDUCTION / 2.0)).abs() < 1e-9);
}

#[test]
fn trench_belongs_to_the_hex_and_relief_inherits_it() {
    let a = offset_to_axial(10, 20);
    let b = a.neighbors()[0];
    let mut w = world(vec![
        unit("b1", Faction::Blue, UnitKind::Infantry, a),
        unit("b2", Faction::Blue, UnitKind::Infantry, b),
        unit("r1", Faction::Red, UnitKind::Infantry, offset_to_axial(50, 20)),
    ]);
    for _ in 0..30 {
        w.advance();
    }
    assert_eq!(w.units[0].entrench, 30, "停 30 回合工事应为 30");
    // 换防：b1 撤出，b2 进来
    w.units[0].path = vec![a.neighbors()[3]];
    w.units[0].move_required = HEX_MOVE_COST;
    w.units[1].path = vec![a];
    w.units[1].move_required = HEX_MOVE_COST;
    for _ in 0..6 {
        w.advance();
    }
    let b2 = w.units.iter().find(|u| u.id == "b2").unwrap();
    assert_eq!(b2.pos, a, "b2 应已进入阵地");
    assert!(b2.entrench >= 30, "换防上来的连应立刻享有阵地的工事：{}", b2.entrench);
}

#[test]
fn trench_only_covers_its_front() {
    // 工事朝东（方向 0）：从东面打吃满工事，从西面（背后）打不吃
    let loss = |attack_dir: usize| {
        let c = offset_to_axial(30, 20);
        let mut units = vec![unit("r1", Faction::Red, UnitKind::Infantry, c)];
        let mut a = unit("b0", Faction::Blue, UnitKind::Infantry, c.neighbors()[attack_dir]);
        a.path = vec![c];
        a.move_required = HEX_MOVE_COST;
        units.push(a);
        let mut w = world(units);
        w.fortify_dir(c, 0, ENTRENCH_MAX);
        w.advance();
        INFANTRY.max_strength - w.units.iter().find(|u| u.id == "r1").unwrap().strength
    };
    let front = loss(0);
    let side = loss(1);
    let rear = loss(3);
    assert!((front - side).abs() < 1e-6, "相邻方向也在正面 120° 内：{front} vs {side}");
    // 背面没有工事（挨近战的回合也不挖）
    assert!((front / entrench_factor(ENTRENCH_MAX) - rear / entrench_factor(0)).abs() < 1e-6, "front {front} rear {rear}");
}

#[test]
fn captured_trench_stays_and_faces_the_old_way() {
    let c = offset_to_axial(30, 20);
    let mut w = world(vec![unit("b1", Faction::Blue, UnitKind::Infantry, c)]);
    w.fortify_dir(c, 0, ENTRENCH_MAX);
    // 换成红方停在这一格：工事还在（不清零）
    w.units[0].faction = Faction::Red;
    w.advance();
    assert_eq!(w.units[0].entrench, ENTRENCH_MAX, "易手后工事仍在");
}

#[test]
fn no_digging_while_in_melee() {
    // 守军停着，被贴脸的敌连每回合冲一次：这几回合守军所在格一点都不挖
    let c = offset_to_axial(30, 20);
    let e = c.neighbors()[0];
    let mut atk = unit("r1", Faction::Red, UnitKind::Infantry, e);
    atk.strength = 200.0;
    let mut w = world(vec![unit("b1", Faction::Blue, UnitKind::Infantry, c), atk]);
    for _ in 0..3 {
        if let Some(r) = w.units.iter_mut().find(|u| u.id == "r1") {
            r.path = vec![c];
            r.move_required = HEX_MOVE_COST;
        }
        w.advance();
        let b = w.units.iter().find(|u| u.id == "b1").expect("守军还在");
        assert_eq!(b.entrench, 0, "近战中的格不该挖");
    }
}

#[test]
fn no_digging_under_bombardment() {
    // 守军停着挨炮：挨炮的回合不挖；炮撤走了才开始挖
    let c = offset_to_axial(30, 20);
    let gun_pos = offset_to_axial(36, 20);
    let mut w = world(vec![unit("b1", Faction::Blue, UnitKind::Infantry, c), unit("r1", Faction::Red, UnitKind::Artillery, gun_pos)]);
    for _ in 0..3 {
        if let Some(r) = w.units.iter_mut().find(|u| u.id == "r1") {
            r.bombard_target = Some(c);
        }
        w.advance();
        let b = w.units.iter().find(|u| u.id == "b1").unwrap();
        assert!(b.strength < INFANTRY.max_strength, "应当挨了炮");
        assert_eq!(b.entrench, 0, "挨炮的格不该挖");
    }
    // 炮撤走（炮兵没有指定目标也会自动打射程内的敌人，所以直接撤出战场）
    w.units.retain(|u| u.id != "r1");
    w.advance();
    assert_eq!(w.units.iter().find(|u| u.id == "b1").unwrap().entrench, 1, "不挨炮了就开始挖");
}

/// 远处的敌人夹在两个方向之间时，朝夹角小的那面挖，最多偏 30 度
#[test]
fn far_enemies_pick_the_nearest_of_the_six_faces() {
    let me = offset_to_axial(20, 20);
    let xy = |a: Axial| (a.q as f64 + a.r as f64 / 2.0, a.r as f64 * 3f64.sqrt() / 2.0);
    let (x0, y0) = xy(me);
    for q in -10..=10 {
        for r in -10..=10 {
            let t = Axial { q: me.q + q, r: me.r + r };
            let Some(d) = hex_dir_toward(me, t) else { continue };
            let n = me.neighbors()[d];
            let ((ax, ay), (bx, by)) = (xy(n), xy(t));
            let (ax, ay, bx, by) = (ax - x0, ay - y0, bx - x0, by - y0);
            let off = ((ax * bx + ay * by) / (ax.hypot(ay) * bx.hypot(by))).clamp(-1.0, 1.0).acos().to_degrees();
            assert!(off <= 30.01, "({q},{r}) 偏了 {off:.0} 度");
        }
    }
}

/// 运输队从背后靠近不会让守军掉头挖
#[test]
fn trenches_ignore_enemy_transports() {
    let me = offset_to_axial(20, 20);
    let (east, west) = (Axial { q: me.q + 5, r: me.r }, Axial { q: me.q - 3, r: me.r });
    let mut w = world(vec![unit("a", Faction::Blue, UnitKind::Infantry, me), unit("e", Faction::Red, UnitKind::Infantry, east), unit("t", Faction::Red, UnitKind::Transport, west)]);
    w.advance();
    let t = w.tiles.iter().find(|t| t.pos == me).unwrap();
    assert!(t.dug[hex_dir_toward(me, east).unwrap()] > 0 && t.dug[hex_dir_toward(me, west).unwrap()] == 0, "{:?}", t.dug);
}

/// 两面都有同样近的敌人：轮流挖，总速度不变；一面更近就只挖那面
#[test]
fn equally_near_enemies_share_the_digging() {
    let me = offset_to_axial(20, 20);
    let run = |west: i32| {
        let (e, o) = (Axial { q: me.q + 6, r: me.r }, Axial { q: me.q - west, r: me.r });
        let mut w = world(vec![unit("a", Faction::Blue, UnitKind::Infantry, me), unit("e", Faction::Red, UnitKind::Infantry, e), unit("o", Faction::Red, UnitKind::Infantry, o)]);
        for _ in 0..10 { w.advance(); }
        let t = w.tiles.iter().find(|t| t.pos == me).unwrap();
        (t.dug[hex_dir_toward(me, e).unwrap()], t.dug[hex_dir_toward(me, o).unwrap()])
    };
    assert_eq!(run(6), (5, 5));
    assert_eq!(run(7), (10, 0));
}

fn dig(unit: &str, d: i32) -> Order {
    Order { unit: unit.into(), dig: Some(d), ..Default::default() }
}

/// 指挥官下令朝哪面挖就朝哪面挖，直到改令、交回自动或离开这一格
#[test]
fn commander_picks_the_face() {
    let a = offset_to_axial(10, 20);
    let mut w = world(vec![
        unit("b1", Faction::Blue, UnitKind::Infantry, a),
        unit("r1", Faction::Red, UnitKind::Infantry, offset_to_axial(15, 20)),
    ]);
    let k = (20 * 60 + 10) as usize;
    let auto = hex_dir_toward(a, offset_to_axial(15, 20)).unwrap();
    let back = (auto + 3) % 6;
    assert!(w.apply_orders(Faction::Blue, &[dig("b1", back as i32)]).is_empty());
    for _ in 0..5 {
        w.advance();
    }
    assert_eq!((w.tiles.dug(k)[back], w.tiles.dug(k)[auto]), (5, 0));
    assert!(w.apply_orders(Faction::Blue, &[dig("b1", -1)]).is_empty());
    w.advance();
    assert_eq!((w.tiles.dug(k)[back], w.tiles.dug(k)[auto]), (5, 1), "交回自动就朝看得见的敌人");
    assert_eq!(w.apply_orders(Faction::Blue, &[dig("b1", 6)]).len(), 1, "方向越界要拒绝");
    assert_eq!(w.apply_orders(Faction::Blue, &[dig("r1", 0)]).len(), 1, "不能指挥敌军");
    // 离开那一格，命令作废
    w.apply_orders(Faction::Blue, &[dig("b1", back as i32)]);
    w.units[0].pos = a.neighbors()[back];
    w.advance();
    assert!(w.dig_face.is_empty());
}

/// 引擎自动挖时不偷看迷雾：看不见的敌人不算，朝敌方大本营挖
#[test]
fn automatic_digging_ignores_unseen_enemies() {
    let a = offset_to_axial(20, 20);
    let mut w = world(vec![
        unit("b1", Faction::Blue, UnitKind::Infantry, a),
        unit("r1", Faction::Red, UnitKind::Infantry, offset_to_axial(5, 20)),
    ]);
    w.advance();
    let t = w.tiles.iter().nth(20 * 60 + 20).unwrap();
    let hq = hex_dir_toward(a, w.terrain.hq(Faction::Red)).unwrap();
    assert_eq!(t.dug[hq], 1);
    assert_eq!(t.dug.iter().sum::<i32>(), 1);
}

/// 炮击按这一回合的工事算：下了令走的连已经出了壕，和从平地上走的挨得一样重
#[test]
fn shells_see_this_turns_trench() {
    let c = offset_to_axial(30, 20);
    let loss = |dug: i32| {
        let mut w = world(vec![unit("b1", Faction::Blue, UnitKind::Infantry, c), unit("r1", Faction::Red, UnitKind::Artillery, offset_to_axial(36, 20))]);
        w.fortify(c, dug); // 停着的时候记下工事，再下令走
        w.units[0].path = vec![c.neighbors()[3]];
        w.units[0].move_required = HEX_MOVE_COST;
        w.units[1].bombard_target = Some(c);
        w.advance();
        INFANTRY.max_strength - w.units[0].strength
    };
    assert!(loss(0) > 0.0);
    assert!((loss(ENTRENCH_MAX) - loss(0)).abs() < 1e-9, "壕里走 {}，平地走 {}", loss(ENTRENCH_MAX), loss(0));
}
