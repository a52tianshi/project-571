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
