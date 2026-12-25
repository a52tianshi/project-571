//! 引擎规则测试：编制与部署、步兵火力、炮火压制、分散下令、外部命令校验、确定性与随机数参考值。

use project571_rs::engine::*;
use std::collections::{HashMap, HashSet};

fn unit(id: &str, faction: Faction, kind: UnitKind, pos: Axial, strength: f64) -> Unit {
    Unit {
        id: id.into(),
        name: id.into(),
        faction,
        kind,
        pos,
        strength,
        morale: 100.0,
        path: vec![],
        bombard_target: None,
        move_progress: 0,
        move_required: 0,
        attack_penalty: 1.0,
        entrench: 0,
        dug_ticks: 0,
    }
}

#[test]
fn pcg_matches_go_reference_stream() {
    // Go: rand.NewPCG(1, 2) 的前三个 Uint64（随机数实现最初移植自 Go math/rand/v2，保持位级一致）
    let mut p = Pcg::new(1, 2);
    assert_eq!([p.uint64(), p.uint64(), p.uint64()], [0xc4f5a58656eef510, 0x9dcec3ad077dec6c, 0xc8d04605312f8088]);
}

#[test]
fn same_seed_gives_identical_battle() {
    let run = || {
        let mut w = World::new_scaled_seeded(GameMode::Eve, Doctrine::Spearhead, Doctrine::Counter, 60, 3, 4);
        for _ in 0..150 {
            w.advance();
        }
        w.units.iter().map(|u| format!("{}:{},{}:{:.12}", u.id, u.pos.q, u.pos.r, u.strength)).collect::<Vec<_>>()
    };
    assert_eq!(run(), run(), "同一种子必须得到逐位相同的对局");
}

#[test]
fn standard_scenario_is_platoon_level_division_300v300() {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Dispersed);
    let st = w.snapshot();
    assert_eq!(st.scenario_title, "571号师级会战 · 300 vs 300 个排 攻占大本营或全歼");
    assert_eq!((st.cols, st.rows), (92, 64));
    let count = |f: Faction, k: UnitKind| st.units.iter().filter(|u| u.faction == f && u.kind == k).count();
    assert_eq!(count(Faction::Blue, UnitKind::Infantry), 240);
    assert_eq!(count(Faction::Blue, UnitKind::Artillery), 60);
    assert_eq!(count(Faction::Red, UnitKind::Infantry), 240);
    assert_eq!(count(Faction::Red, UnitKind::Artillery), 60);
    let b1 = st.units.iter().find(|u| u.id == "b-inf-001").unwrap();
    assert_eq!(b1.name, "蓝步兵1连1排");
    let b3 = st.units.iter().find(|u| u.id == "b-inf-003").unwrap();
    let b4 = st.units.iter().find(|u| u.id == "b-inf-004").unwrap();
    assert_eq!((b3.name.as_str(), b3.pos), ("蓝步兵1连3排", b1.pos), "一个连的 3 个排开局在同一格");
    assert_eq!(b4.name, "蓝步兵2连1排");
    assert_ne!(b4.pos, b1.pos);
    // 建制按折合的连数算
    for (n, want) in [(30, "团级"), (120, "团级"), (123, "师级"), (450, "师级"), (453, "军级"), (1500, "军级"), (1503, "集团军级")] {
        assert_eq!(echelon_name(n), want, "n={n}");
    }
}

#[test]
fn scaled_scenarios_are_point_symmetric_at_every_size() {
    for n in [10, 50, 100, 250, 300, 400, 1000, 2500] {
        let w = World::new_scaled(GameMode::Eve, Doctrine::Balanced, Doctrine::Balanced, n);
        assert_eq!(w.units.len() as i32, 2 * n, "n={n}");
        assert_eq!(w.rows % 2, 0, "n={n}: 行数必须为偶数才能中心对称");
        let mut seen: HashMap<Axial, i32> = HashMap::new();
        let mut ids = HashSet::new();
        let by_cell: HashMap<(i32, i32), Faction> = w.units.iter().map(|u| (axial_to_offset(u.pos), u.faction)).collect();
        for u in &w.units {
            assert!(ids.insert(u.id.clone()), "n={n}: 重复 id {}", u.id);
            let k = seen.entry(u.pos).or_insert(0);
            *k += 1;
            assert!(*k <= PLATOONS_PER_COMPANY, "n={n}: 开局一格超过一个连 {:?}", u.pos);
            let (c, r) = axial_to_offset(u.pos);
            assert!(c >= 0 && c < w.cols && r >= 0 && r < w.rows);
            assert_eq!((u.faction == Faction::Blue), c < w.cols / 2, "n={n}: {} 在错误的半场", u.id);
            assert_eq!(by_cell.get(&(w.cols - 1 - c, w.rows - 1 - r)), Some(&u.faction.enemy()), "n={n}: {} 没有中心对称的敌方单位", u.id);
        }
        let art = w.units.iter().filter(|u| u.kind == UnitKind::Artillery).count() as i32;
        assert_eq!(art, 2 * (n / 5));
    }
}

#[test]
fn stacking_reduces_attack_only_not_defense() {
    let trial = |stack: usize| -> f64 {
        let mut w = World::new_battle(GameMode::Pve, Doctrine::Balanced, Doctrine::Balanced);
        w.disable_variance = true;
        let art = offset_to_axial(30, 30);
        let def = offset_to_axial(33, 30);
        w.units = vec![unit("b-art", Faction::Blue, UnitKind::Artillery, art, 20.0)];
        for k in 0..stack {
            w.units.push(unit(&format!("r-def-{k}"), Faction::Red, UnitKind::Infantry, def, 100.0));
        }
        w.issue_order(&["b-art".to_string()], def, false).unwrap();
        let st = w.step();
        100.0 - st.units.iter().find(|u| u.id == "r-def-0").map(|u| u.strength).unwrap_or(0.0)
    };
    assert_eq!(trial(1), trial(3), "堆叠不应改变防御（同一守军受到的炮击伤害应相同）");
}

#[test]
fn infantry_fires_at_two_hexes_while_advancing() {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Balanced, Doctrine::Balanced);
    w.disable_variance = true;
    let (bp, rp) = (offset_to_axial(40, 30), offset_to_axial(42, 30));
    assert_eq!(hex_distance(bp, rp), 2);
    w.units = vec![unit("b-inf", Faction::Blue, UnitKind::Infantry, bp, 100.0), unit("r-inf", Faction::Red, UnitKind::Infantry, rp, 100.0)];
    w.issue_order(&["b-inf".to_string()], offset_to_axial(41, 30), false).unwrap();
    let st = w.step();
    let red = st.units.iter().find(|u| u.id == "r-inf").unwrap();
    let blue = st.units.iter().find(|u| u.id == "b-inf").unwrap();
    assert!(red.strength < 100.0, "隔一格的敌军应挨步兵火力");
    assert!(st.events.iter().any(|e| e.kind == "ranged" && e.summary.contains("火力")));
    assert!(blue.move_progress > 0, "开火的步兵不应停步");
}

#[test]
fn artillery_fire_suppresses_but_does_not_pin() {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Balanced, Doctrine::Balanced);
    w.disable_variance = true;
    let (ap, ip) = (offset_to_axial(50, 30), offset_to_axial(42, 30));
    w.units = vec![unit("r-art", Faction::Red, UnitKind::Artillery, ap, 20.0), unit("b-inf", Faction::Blue, UnitKind::Infantry, ip, 100.0)];
    w.issue_order(&["b-inf".to_string()], ap, false).unwrap();
    let st = w.step();
    let inf = st.units.iter().find(|u| u.id == "b-inf").unwrap();
    assert!(inf.strength < 100.0, "步兵应在炮兵射程内挨炸");
    assert_eq!(inf.move_progress, 2, "被压制的步兵行军进度应 +2（速度 3-1），而不是原地不动");
}

#[test]
fn group_order_spreads_infantry_and_attacks_from_several_sides() {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Balanced, Doctrine::Balanced);
    let ids: Vec<String> = w.units.iter().filter(|u| u.faction == Faction::Blue && u.kind == UnitKind::Infantry).take(20).map(|u| u.id.clone()).collect();
    let target = w.units.iter().find(|u| u.faction == Faction::Red && u.kind == UnitKind::Infantry).unwrap().pos;
    let st = w.issue_order(&ids, target, false).unwrap();
    let mut stand: HashMap<Axial, usize> = HashMap::new();
    for u in st.units.iter().filter(|u| u.faction == Faction::Blue && !u.path.is_empty()) {
        let last = *u.path.last().unwrap();
        let spot = if hex_distance(last, target) <= 3 && u.path.len() >= 2 { u.path[u.path.len() - 2] } else { last };
        *stand.entry(spot).or_insert(0) += 1;
    }
    assert!(stand.values().all(|&n| n <= GROUP_SLOT_CAP as usize), "每个进攻位置最多 {GROUP_SLOT_CAP} 个排：{stand:?}");
    assert!(stand.len() >= 3, "应从多个位置进攻");
}

#[test]
fn external_orders_are_validated() {
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Balanced, Doctrine::Balanced, 10, 1, 1);
    w.ai_external = true;
    let enemy = w.units.iter().find(|u| u.faction == Faction::Red).unwrap().clone();
    let mine = w.units.iter().find(|u| u.faction == Faction::Blue && u.kind == UnitKind::Infantry).unwrap().clone();
    let rej = w.apply_orders(
        Faction::Blue,
        &[
            Order { unit: enemy.id.clone(), hold: true, ..Default::default() },
            Order { unit: mine.id.clone(), bombard: Some(enemy.pos), ..Default::default() },
            Order { unit: mine.id.clone(), path: Some(vec![offset_to_axial(0, 0)]), ..Default::default() },
        ],
    );
    assert_eq!(rej.len(), 3, "{rej:?}");
    assert!(rej[0].contains("不是本方") && rej[1].contains("只有炮兵") && rej[2].contains("已截断"));
}

/// 3 个排 = 1 个连：一格 3 个满编排对一格 3 个满编排，每个排每回合掉的兵力（百分制）
/// 和旧规则一个满编连对一个满编连一样。
#[test]
fn three_platoons_fight_like_one_company() {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Balanced, Doctrine::Balanced);
    w.disable_variance = true;
    w.ai_external = true;
    let (bp, rp) = (offset_to_axial(40, 30), offset_to_axial(41, 30));
    assert_eq!(hex_distance(bp, rp), 1);
    w.units.clear();
    for k in 0..3 {
        w.units.push(unit(&format!("b{k}"), Faction::Blue, UnitKind::Infantry, bp, 100.0));
        w.units.push(unit(&format!("r{k}"), Faction::Red, UnitKind::Infantry, rp, 100.0));
    }
    for k in 0..3 {
        w.issue_order(&[format!("b{k}")], rp, false).unwrap(); // 逐个下令，免得分组命令把它们分散开
    }
    let st = w.step();
    // 旧规则一个连：攻 18 对防 24 → max(1.5, 18×0.14)×0.15 = 0.378；守方还手同样 18 对 24。
    // 守方停着、这一回合挖出 1 点工事（近战满值减 45%），攻方没有。
    for u in st.units.iter() {
        let want = if u.faction == Faction::Red { 0.378 * (1.0 - 0.45 / 240.0) } else { 0.378 };
        assert!((100.0 - u.strength - want).abs() < 1e-9, "{} 掉了 {}", u.id, 100.0 - u.strength);
    }
}

/// 3 个炮兵排 = 1 个炮兵连：轰一格 3 个步兵排，每个排掉的和旧规则一个炮兵连轰一个步兵连一样（0.225）。
#[test]
fn three_gun_platoons_bombard_like_one_battery() {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Balanced, Doctrine::Balanced);
    w.disable_variance = true;
    w.ai_external = true;
    let (ap, tp) = (offset_to_axial(30, 30), offset_to_axial(35, 30));
    w.units.clear();
    for k in 0..3 {
        w.units.push(unit(&format!("a{k}"), Faction::Blue, UnitKind::Artillery, ap, 20.0));
        w.units.push(unit(&format!("r{k}"), Faction::Red, UnitKind::Infantry, tp, 100.0));
    }
    let ids: Vec<String> = (0..3).map(|k| format!("a{k}")).collect();
    w.issue_order(&ids, tp, false).unwrap();
    let st = w.step();
    for u in st.units.iter().filter(|u| u.faction == Faction::Red) {
        let want = 0.225 * (1.0 - 0.65 / 240.0); // 守方这一回合挖出 1 点工事（炮击满值减 65%）
        assert!((100.0 - u.strength - want).abs() < 1e-9, "{} 掉了 {}", u.id, 100.0 - u.strength);
    }
}
