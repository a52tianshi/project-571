//! 近战：每个连用自己的攻防结算，攻击、防御不先加总。
use project571_rs::engine::*;

fn unit(id: &str, faction: Faction, pos: Axial) -> Unit {
    Unit { id: id.into(), name: id.into(), faction, kind: UnitKind::Infantry, pos, strength: 100.0, morale: 100.0, supply: 100.0, path: vec![], bombard_target: None, move_progress: 0, move_required: 0, attack_penalty: 1.0, entrench: 0, dug_ticks: 0, still: 0 }
}

/// 5 个连从 5 个方向围攻一个没有工事的连：
/// 每个攻方 18 × 夹击 1.8 = 32.4 对防御 24 → (0.14×24 + 0.38×8.4)×0.15 = 0.9828，5 个相加 4.914；
/// 守方 18 的反击按 5 个攻方平分（防御 24）→ 每个攻方掉 max(1.5, 2.52)×0.15 / 5 × 进攻代价 1.5 = 0.1134。
#[test]
fn each_company_uses_its_own_attack_and_defense() {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead);
    w.disable_variance = true;
    w.ai_external = true;
    let c = offset_to_axial(40, 30);
    let ring = [(1, 0), (1, -1), (0, -1), (-1, 0), (-1, 1)];
    w.units = vec![unit("r", Faction::Red, c)];
    for (k, (dq, dr)) in ring.iter().enumerate() {
        w.units.push(unit(&format!("b{k}"), Faction::Blue, Axial { q: c.q + dq, r: c.r + dr }));
    }
    w.units.push(unit("b-far", Faction::Blue, offset_to_axial(2, 2)));
    w.units.push(unit("r-far", Faction::Red, offset_to_axial(89, 61)));
    let orders: Vec<_> = (0..5).map(|k| project571_rs::engine::Order { unit: format!("b{k}"), path: Some(vec![c]), ..Default::default() }).collect();
    assert!(w.apply_orders(Faction::Blue, &orders).is_empty());
    w.advance();
    let r = w.units.iter().find(|u| u.id == "r").unwrap();
    // 守方挨近战的这一回合不挖工事（交战时不挖），5 路都按没有工事算
    let want = 5.0 * 0.9828;
    assert!((100.0 - r.strength - want).abs() < 1e-6, "守方掉 {}", 100.0 - r.strength);
    for k in 0..5 {
        let b = w.units.iter().find(|u| u.id == format!("b{k}")).unwrap();
        assert!((100.0 - b.strength - 0.378 / 5.0 * ATTACKER_LOSS_FACTOR).abs() < 1e-9, "b{k} 掉 {}", 100.0 - b.strength);
    }
}

/// 两个连在空地上（远离对方）的小战场：返回世界和两个连的下标辅助
fn duel() -> World {
    let mut w = World::new_battle(GameMode::Pve, Doctrine::Spearhead, Doctrine::Spearhead);
    w.disable_variance = true;
    w.ai_external = true;
    w.units = vec![unit("b-far", Faction::Blue, offset_to_axial(2, 2)), unit("r-far", Faction::Red, offset_to_axial(89, 61))];
    w
}

fn st(w: &World, id: &str) -> f64 {
    w.units.iter().find(|u| u.id == id).map(|u| u.strength).unwrap_or(0.0)
}

fn attack(w: &mut World, f: Faction, id: &str, to: Axial) {
    assert!(w.apply_orders(f, &[Order { unit: id.into(), path: Some(vec![to]), ..Default::default() }]).is_empty());
}

/// 没有工事、一对一：兵力相等时每回合战损比 = ATTACKER_LOSS_FACTOR；打到进攻方折损一半，累计战损比约 1.5 : 1。
#[test]
fn attacker_pays_one_and_a_half() {
    let mut w = duel();
    let (a, d) = (offset_to_axial(40, 30), offset_to_axial(41, 30));
    w.units.push(unit("b", Faction::Blue, a));
    w.units.push(unit("r", Faction::Red, d));
    attack(&mut w, Faction::Blue, "b", d);
    let mut first = None;
    while st(&w, "b") > 50.0 {
        let (b0, r0) = (st(&w, "b"), st(&w, "r"));
        // 测“没有工事”：每回合推进前清掉工事，并让守方这回合挖不了（挖工事在近战前结算）
        for k in 0..w.tiles.len() {
            w.tiles.set_dug(k, [0; 6]);
        }
        let ri = w.units.iter().position(|u| u.id == "r").unwrap();
        // 测的是伤害公式：补给每回合补满，不让长时间近战耗光补给、攻击打折
        for u in w.units.iter_mut() {
            u.supply = tpl(u.kind).max_supply;
        }
        w.units[ri].path = vec![d]; // 原地的“路线”：不算停着，不挖工事；下一步就是自己脚下，不算进攻
        w.advance();
        w.units.iter_mut().find(|u| u.id == "r").unwrap().path.clear();
        first.get_or_insert((b0 - st(&w, "b")) / (r0 - st(&w, "r")));
    }
    let first = first.unwrap();
    assert!((first - ATTACKER_LOSS_FACTOR).abs() < 1e-9, "兵力相等时每回合战损比 {first}");
    let total = (100.0 - st(&w, "b")) / (100.0 - st(&w, "r"));
    assert!((total - 1.5).abs() < 0.03, "折损一半时累计战损比 {total}");
}

/// 挨打的连不能主动发起新的进攻（只能防守、照样反击）；已经先打起来的进攻不受影响。
#[test]
fn defender_cannot_start_attack() {
    let mut w = duel();
    // r 先进攻 b；之后 b 想去打旁边的 r2 —— 不行
    let b = offset_to_axial(40, 30);
    let r = offset_to_axial(41, 30);
    let r2 = offset_to_axial(40, 29);
    w.units.push(unit("b", Faction::Blue, b));
    w.units.push(unit("r", Faction::Red, r));
    w.units.push(unit("r2", Faction::Red, r2));
    attack(&mut w, Faction::Red, "r", b);
    w.advance();
    assert!(w.attacking.contains("r"));
    attack(&mut w, Faction::Blue, "b", r2);
    let before = st(&w, "r2");
    w.advance();
    assert_eq!(st(&w, "r2"), before, "挨打的 b 不该打得到 r2");
    assert!(!w.attacking.contains("b"));
    assert!(w.attacking.contains("r"), "r 的进攻照常");
    // r 停手以后，b 就能去打 r2 了
    assert!(w.apply_orders(Faction::Red, &[Order { unit: "r".into(), hold: true, ..Default::default() }]).is_empty());
    attack(&mut w, Faction::Blue, "b", r2);
    w.advance();
    assert!(st(&w, "r2") < before, "没人打 b 了，b 应该能进攻");
}

/// 已经在进攻的连挨了打，进攻照常（先手不丢）；两个连同一回合互相发起进攻，两边都算进攻方。
#[test]
fn ongoing_and_simultaneous_attacks() {
    let mut w = duel();
    let b = offset_to_axial(40, 30);
    let r = offset_to_axial(41, 30);
    w.units.push(unit("b", Faction::Blue, b));
    w.units.push(unit("r", Faction::Red, r));
    attack(&mut w, Faction::Blue, "b", r);
    attack(&mut w, Faction::Red, "r", b);
    w.advance();
    assert!(w.attacking.contains("b") && w.attacking.contains("r"), "同时互攻两边都是进攻方");
    // b 继续进攻；新来的 r3 从另一边打 b：b 的进攻照常
    let r3 = offset_to_axial(39, 30);
    w.units.push(unit("r3", Faction::Red, r3));
    attack(&mut w, Faction::Red, "r3", b);
    w.advance();
    assert!(w.attacking.contains("b"), "已经在进攻的 b 挨了打也照常进攻");
}

/// 行军途中挨打：行军中断（攒的行军进度清零），防御照常。
#[test]
fn attacked_on_the_march_loses_progress() {
    let mut w = duel();
    let b = offset_to_axial(40, 30);
    let r = offset_to_axial(41, 30);
    w.units.push(unit("b", Faction::Blue, b));
    w.units.push(unit("r", Faction::Red, r));
    // b 往西走：先让它攒一回合进度
    assert!(w.apply_orders(Faction::Blue, &[Order { unit: "b".into(), path: Some(vec![offset_to_axial(39, 30), offset_to_axial(38, 30)]), ..Default::default() }]).is_empty());
    w.advance();
    let p = w.units.iter().find(|u| u.id == "b").unwrap().move_progress;
    assert!(p > 0, "应该攒了行军进度");
    let bpos = w.units.iter().find(|u| u.id == "b").unwrap().pos;
    attack(&mut w, Faction::Red, "r", bpos);
    w.advance();
    let bu = w.units.iter().find(|u| u.id == "b").unwrap();
    assert_eq!(bu.move_progress, 0, "挨打应中断行军");
    assert_eq!(bu.pos, b, "挨打这回合走不了");
}
