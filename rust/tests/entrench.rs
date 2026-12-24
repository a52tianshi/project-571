//! 战壕（属于格子）：有己方部队停着就逐级挖壕；同格共享、换防的连立刻享有；离开的连不再享有；被敌方占领清零。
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
        path: Vec::new(),
        bombard_target: None,
        move_progress: 0,
        move_required: 0,
        attack_penalty: 1.0,
        entrench: 0,
        dug_ticks: 0,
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
    for t in 1..=ENTRENCH_LEVELS[2] + 10 {
        w.advance();
        let want = if t >= 72 { 3 } else if t >= 24 { 2 } else if t >= 6 { 1 } else { 0 };
        assert_eq!(w.units[0].entrench, want, "第 {t} 回合");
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
    let loss = |level: i32| {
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
        w.fortify(c, Faction::Red, (entrench_ticks_for(level) - 1).max(0)); // 本回合 +1 后恰为 level 级
        w.advance();
        let r = w.units.iter().find(|u| u.id == "r1").unwrap();
        assert_eq!(r.entrench, level);
        INFANTRY.max_strength - r.strength
    };
    let open = loss(0);
    let dug = loss(ENTRENCH_MAX);
    let want = open * entrench_factor(ENTRENCH_MAX);
    assert!((dug - want).abs() < 1e-6, "open {open} dug {dug} want {want}");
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
    assert_eq!(w.units[0].entrench, 2, "停 30 回合应有 2 级");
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
    assert_eq!(b2.entrench, 2, "换防上来的连应立刻享有阵地的工事");
}
