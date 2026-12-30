//! 公共骑兵队（ai/cavalry.rs）：只管骑兵，别的兵种的命令一条都不改。
use project571_rs::ai::cavalry::Corps;
use project571_rs::engine::*;

fn at(c: i32, r: i32) -> Axial {
    offset_to_axial(c, r)
}

fn unit(id: &str, faction: Faction, kind: UnitKind, pos: Axial) -> Unit {
    let t = tpl(kind);
    Unit { id: id.into(), name: id.into(), faction, kind, pos, strength: t.max_strength, morale: t.max_morale, supply: t.max_supply, path: vec![], bombard_target: None, move_progress: 0, move_required: 0, attack_penalty: 1.0, entrench: 0, dug_ticks: 0, still: 0 }
}

/// 蓝方：战线在第 30 列，一门炮在 (26,28)，4 个骑兵连在它后面。
fn field() -> World {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead);
    w.ai_external = true;
    w.units = vec![unit("gun", Faction::Blue, UnitKind::Artillery, at(26, 28))];
    for i in 0..5 {
        w.units.push(unit(&format!("inf{i}"), Faction::Blue, UnitKind::Infantry, at(30, 10 + 9 * i)));
        if i < 4 {
            w.units.push(unit(&format!("cav{i}"), Faction::Blue, UnitKind::Cavalry, at(23, 25 + 2 * i)));
        }
    }
    w
}

fn base() -> Vec<Order> {
    vec![Order { unit: "cav0".into(), move_to: Some(at(40, 28)), ..Default::default() }, Order { unit: "inf0".into(), hold: true, ..Default::default() }]
}

/// 骑兵连的行军终点
fn ends(out: &[Order]) -> Vec<Axial> {
    out.iter().filter(|o| o.unit.starts_with("cav")).filter_map(|o| o.path.as_ref()?.last().copied()).collect()
}

#[test]
fn without_a_mission_waits_behind_the_guns() {
    let mut w = field();
    w.units.push(unit("far", Faction::Red, UnitKind::Infantry, at(55, 28)));
    let out = Corps::default().take_over(&w, Faction::Blue, base());
    assert!(out.iter().any(|o| o.unit == "inf0" && o.hold), "步兵的命令不动");
    assert_eq!(out.iter().filter(|o| o.unit.starts_with("cav")).count(), 4, "原 AI 给骑兵的命令被换掉");
    assert!(ends(&out).iter().all(|&p| axial_to_offset(p).0 == 24), "停在炮后 2 列");
}

#[test]
fn without_guns_the_original_ai_keeps_its_cavalry() {
    let mut w = field();
    w.units.retain(|u| u.id != "gun");
    assert_eq!(format!("{:?}", Corps::default().take_over(&w, Faction::Blue, base())), format!("{:?}", base()));
}

#[test]
fn intercepts_infantry_that_reaches_the_guns() {
    let mut w = field();
    let foe = at(29, 28);
    w.units.push(unit("foe", Faction::Red, UnitKind::Infantry, foe));
    let out = Corps::default().take_over(&w, Faction::Blue, base());
    // 步兵的命令没动；4 个骑兵连各去一个不同的相邻格
    assert!(out.iter().any(|o| o.unit == "inf0" && o.hold));
    let ends: std::collections::HashSet<Axial> = out.iter().filter(|o| o.unit.starts_with("cav")).map(|o| *o.path.as_ref().unwrap().last().unwrap()).collect();
    assert_eq!(ends.len(), 4);
    assert!(ends.iter().all(|&p| hex_distance(p, foe) == 1));
    assert!(w.apply_orders(Faction::Blue, &out).is_empty(), "命令都该合法");
}

#[test]
fn raids_only_unguarded_guns() {
    let mut w = field();
    let gun = at(35, 28);
    w.units.push(unit("fgun", Faction::Red, UnitKind::Artillery, gun));
    let raiders = |w: &World| ends(&Corps::default().take_over(w, Faction::Blue, vec![])).iter().filter(|&&p| hex_distance(p, gun) == 1).count();
    assert_eq!(raiders(&w), 4);
    w.units.push(unit("guard", Faction::Red, UnitKind::Infantry, at(36, 28)));
    assert_eq!(raiders(&w), 0, "有步兵护着的炮不去碰");
}

#[test]
fn stops_charging_when_the_target_is_gone() {
    let mut w = field();
    let foe = at(29, 28);
    w.units.push(unit("foe", Faction::Red, UnitKind::Infantry, foe));
    let mut c = Corps::default();
    let out = c.take_over(&w, Faction::Blue, vec![]);
    w.apply_orders(Faction::Blue, &out);
    w.units.retain(|u| u.id != "foe");
    let out = c.take_over(&w, Faction::Blue, vec![]);
    assert_eq!(out.len(), 4);
    assert!(ends(&out).iter().all(|&p| hex_distance(p, foe) > 1));
}
