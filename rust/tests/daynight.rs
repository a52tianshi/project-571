//! 昼夜与炮击可见性：夜里视野 4 格；全军看不见不能炮击；炮兵自己看不见、靠友军报位置伤害 ×0.7。
use project571_rs::arena::fogged_world;
use project571_rs::engine::*;

const DAY: i32 = 10;
const NIGHT: i32 = 300;

fn unit(id: &str, faction: Faction, kind: UnitKind, col: i32, row: i32) -> Unit {
    let t = tpl(kind);
    Unit { id: id.into(), name: id.into(), faction, kind, pos: offset_to_axial(col, row), strength: t.max_strength, morale: t.max_morale, supply: t.max_supply, path: vec![], bombard_target: None, move_progress: 0, move_required: 0, attack_penalty: 1.0, entrench: 0, dug_ticks: 0, still: 0 }
}

fn world(tick: i32, mut units: Vec<Unit>) -> World {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead);
    w.disable_variance = true;
    w.ai_external = true;
    w.tick = tick;
    units.push(unit("b-far", Faction::Blue, UnitKind::Infantry, 2, 2));
    units.push(unit("r-far", Faction::Red, UnitKind::Infantry, 65, 53));
    w.units = units;
    w
}

fn get<'a>(w: &'a World, id: &str) -> &'a Unit {
    w.units.iter().find(|u| u.id == id).unwrap()
}

fn bombard(w: &World, id: &str) -> Order {
    Order { unit: "gun".into(), bombard: Some(get(w, id).pos), ..Default::default() }
}

#[test]
fn night_matches_battle_clock() {
    assert_eq!(battle_clock(224), "第1天 20:00");
    assert_eq!(battle_clock(384), "第2天 06:00");
    for (tick, night) in [(0, false), (223, false), (224, true), (383, true), (384, false), (384 + 224, true)] {
        assert_eq!(is_night(tick), night, "第 {tick} 回合");
        assert_eq!(vision_range(tick), if night { NIGHT_VISION_RANGE } else { VISION_RANGE });
    }
    assert_eq!(NIGHT_VISION_RANGE, 4);
}

#[test]
fn fog_shrinks_at_night() {
    for (tick, dist, seen) in [(DAY, 10, true), (DAY, 11, false), (NIGHT, 4, true), (NIGHT, 5, false)] {
        let w = world(tick, vec![unit("b", Faction::Blue, UnitKind::Infantry, 20, 20), unit("r", Faction::Red, UnitKind::Infantry, 20 + dist, 20)]);
        let f = fogged_world(&w, Faction::Blue, 1);
        assert_eq!(f.units.iter().any(|u| u.id == "r"), seen, "第 {tick} 回合，{dist} 格");
    }
}

#[test]
fn unseen_cell_cannot_be_bombarded() {
    let mut w = world(NIGHT, vec![unit("gun", Faction::Blue, UnitKind::Artillery, 20, 20), unit("r", Faction::Red, UnitKind::Infantry, 28, 20)]);
    let o = bombard(&w, "r");
    let rej = w.apply_orders(Faction::Blue, &[o]);
    assert!(rej.len() == 1 && rej[0].contains("看不见"), "{rej:?}");
    // 闲着的炮也不会自动开火
    w.advance();
    assert_eq!(get(&w, "r").strength, 100.0);
    // 移动命令指到看不见的敌军：不能靠它试探出敌军位置，照常行军
    let to = get(&w, "r").pos;
    assert!(w.apply_orders(Faction::Blue, &[Order { unit: "gun".into(), move_to: Some(to), ..Default::default() }]).is_empty());
    assert!(get(&w, "gun").bombard_target.is_none() && !get(&w, "gun").path.is_empty());
    w.advance();
    assert!(!get(&w, "gun").path.is_empty(), "看不见的敌军不该让炮兵停下来开火");
}

#[test]
fn guns_cease_fire_when_target_goes_out_of_sight() {
    let mut w = world(222, vec![unit("gun", Faction::Blue, UnitKind::Artillery, 20, 20), unit("r", Faction::Red, UnitKind::Infantry, 28, 20)]);
    let o = bombard(&w, "r");
    assert!(w.apply_orders(Faction::Blue, &[o]).is_empty());
    w.advance(); // 第 223 回合，还是白天
    let hit = get(&w, "r").strength;
    assert!(hit < 100.0);
    w.advance(); // 第 224 回合入夜，8 格外看不见了
    assert_eq!(get(&w, "r").strength, hit);
    assert!(get(&w, "gun").bombard_target.is_none());
}

/// 一轮炮击打掉多少兵力
fn salvo(tick: i32, spotter: bool, gun_col: i32) -> f64 {
    let mut us = vec![unit("gun", Faction::Blue, UnitKind::Artillery, gun_col, 20), unit("r", Faction::Red, UnitKind::Infantry, 28, 20)];
    if spotter {
        us.push(unit("eye", Faction::Blue, UnitKind::Transport, 28, 24));
    }
    let mut w = world(tick, us);
    let o = bombard(&w, "r");
    assert!(w.apply_orders(Faction::Blue, &[o]).is_empty());
    w.advance();
    100.0 - get(&w, "r").strength
}

#[test]
fn spotted_fire_does_seventy_percent() {
    let direct = salvo(DAY, false, 20);
    assert!(direct > 0.0);
    // 白天自己看得见，有没有观察员都一样
    assert_eq!(salvo(DAY, true, 20), direct);
    // 夜里 8 格外靠友军报位置：正好 0.7 倍（不会被伤害保底吃掉）
    assert!((salvo(NIGHT, true, 20) / direct - SPOTTED_FIRE_FACTOR).abs() < 1e-9);
    // 夜里 4 格内自己看得见，不打折
    assert!((salvo(NIGHT, false, 24) - direct).abs() < 1e-9);
}
