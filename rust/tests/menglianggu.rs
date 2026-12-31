//! 孟良崮：围歼对解围。
use project571_rs::campaign::{by_id, echelons, archived, Campaign, CUT_TICKS, Goal, LINK_UNITS, ROCK};
use project571_rs::engine::*;

fn c() -> &'static Campaign {
    by_id("menglianggu").unwrap()
}

fn war() -> World {
    let mut w = World::new_campaign(c(), 1, 2);
    w.ai_external = true;
    w
}

/// 只留 74 师 `n` 个连（孟良崮上）和一群离得远的援军
fn small(n: usize) -> World {
    let mut w = war();
    let hill = w.terrain.hq(Faction::Blue);
    let mut inside = 0;
    let mut relief = 0;
    w.units.retain(|u| {
        if u.kind != UnitKind::Infantry || u.faction == Faction::Red { return false; }
        if u.id.starts_with("b74-") { inside += 1; inside <= n } else { relief += 1; relief <= LINK_UNITS }
    });
    w.pending.clear();
    for u in &mut w.units {
        u.pos = if u.id.starts_with("b74-") { hill } else { offset_to_axial(5, 5) };
    }
    w
}

#[test]
fn names_split_into_echelons() {
    assert_eq!(echelons("4纵10师1团 3连"), ["4纵", "10师", "1团"]);
    assert_eq!(echelons("74师51旅151团 12连"), ["74师", "51旅", "151团"]);
    assert_eq!(echelons("7军炮兵 1连"), ["7军", "炮兵"]);
    assert_eq!(echelons("鲁南军区 5连"), ["鲁南军区"]);
    assert_eq!(echelons("暂33师第3团第1营（景山） 2连"), ["暂33师", "第3团", "第1营（景山）"]);
    assert_eq!(echelons("新21师第61团"), ["新21师", "第61团"]);
    assert_eq!(echelons("日军第70师团第1大队 1连"), ["日军第70师团", "第1大队"]);
    let tops = |f: Faction| c().groups.iter().filter(|g| g.faction == f).map(|g| echelons(g.name)[0]).collect::<std::collections::HashSet<_>>().len();
    assert_eq!((tops(Faction::Blue), tops(Faction::Red)), (9, 10));
}

#[test]
fn it_is_in_the_lobby_with_all_the_relief_divisions() {
    assert!(archived().any(|x| x.id == "menglianggu"));
    let n: usize = c().groups.iter().map(|g| g.n).sum();
    assert!((2300..2700).contains(&n), "{n}");
    for d in ["b25-", "b83-", "b65-", "b11-", "b07-", "b48-", "b20-", "b05-"] {
        assert!(c().muster(d) >= 6400.0, "{d} 兵力不足");
    }
    assert_eq!((c().clock(c().start_tick).as_str(), c().clock(c().deadline).as_str()), ("5月13日 19:00", "5月16日 16:30"));
    assert_eq!(c().deadline - c().start_tick, 1112);
}

#[test]
fn everyone_can_walk_to_the_hill_and_no_enemies_share_a_hex() {
    let w = war();
    let hill = w.terrain.hq(Faction::Blue);
    let mut at = std::collections::HashMap::new();
    for u in w.units.iter().chain(w.pending.iter().map(|p| &p.1)) {
        assert!(w.terrain.connected(u.pos, hill), "{} 走不到孟良崮", u.name);
        assert_eq!(*at.entry(u.pos).or_insert(u.faction), u.faction, "{} 和敌人同格", u.name);
        assert_eq!(u.entrench, 0);
    }
}

#[test]
fn destroying_the_division_wins_for_the_attacker() {
    let mut w = small(19);
    w.advance();
    assert_eq!(w.winner, Some(Faction::Red), "19 个连不到一成：{}", w.win_reason);
}

#[test]
fn holding_out_wins_for_the_defender() {
    let mut w = small(60);
    w.advance();
    assert_eq!(w.winner, None);
    w.tick = c().deadline;
    w.advance();
    assert_eq!(w.winner, Some(Faction::Blue), "{}", w.win_reason);
}

/// 用解放军在师部外面围一圈（半径 7），圈里 74 师、圈外援军
fn ringed() -> World {
    let mut w = small(60);
    let hill = w.terrain.hq(Faction::Blue);
    let red = war().units.iter().find(|u| u.faction == Faction::Red && u.kind == UnitKind::Infantry).unwrap().clone();
    let ring: Vec<Axial> = w.tiles.iter().map(|t| t.pos).filter(|&p| hex_distance(p, hill) == 7).collect();
    for (k, p) in ring.into_iter().enumerate() {
        w.units.push(Unit { id: format!("r99-{k:02}"), pos: p, ..red.clone() });
    }
    w.rebuild_occupancy();
    w
}

#[test]
fn being_far_from_relief_is_not_an_encirclement() {
    let mut w = small(60);
    for _ in 0..CUT_TICKS + 5 { w.advance(); }
    assert_eq!((w.cut, w.linked), (0, 0), "没人围着不算合围");
}

#[test]
fn relief_wins_only_after_breaking_a_real_encirclement() {
    let Goal::Encircle { hold, .. } = c().goal else { panic!() };
    let mut w = ringed();
    assert!(!w.corridor_open(c(), "b74-"));
    // 围满 6 小时（直接拨表，免得双方打起来）
    w.cut = CUT_TICKS;
    let hill = w.terrain.hq(Faction::Blue);
    for u in w.units.iter_mut().filter(|u| u.faction == Faction::Blue && !u.id.starts_with("b74-")) { u.pos = hill }
    w.advance();
    assert_eq!(w.linked, 0, "圈没打开，援军在里面也不算");
    w.units.retain(|u| u.faction == Faction::Blue);
    w.rebuild_occupancy();
    assert!(w.corridor_open(c(), "b74-"));
    for _ in 0..hold - 1 { w.advance(); }
    assert_eq!(w.winner, None);
    w.advance();
    assert_eq!(w.winner, Some(Faction::Blue), "{}", w.win_reason);
}

#[test]
fn bare_rock_takes_only_half_a_trench() {
    let mut w = small(60);
    let hill = w.terrain.hq(Faction::Blue);
    assert_eq!(w.terrain.ground(hill), ROCK);
    for _ in 0..ENTRENCH_MAX { w.advance(); }
    assert_eq!(w.units.iter().filter(|u| u.pos == hill).map(|u| u.entrench).max(), Some(ENTRENCH_MAX / 2));
}

fn at(c: i32, r: i32) -> Axial { offset_to_axial(c, r) }

fn one(w: &World, prefix: &str, kind: UnitKind, pos: Axial, supply: f64) -> Unit {
    let mut u = w.units.iter().find(|u| u.id.starts_with(prefix) && u.kind == kind).unwrap().clone();
    u.pos = pos;
    u.supply = supply;
    u
}

fn town(name: &str) -> Axial {
    let p = c().places.iter().find(|p| p.0 == name).unwrap();
    at(p.1, p.2)
}

#[test]
fn the_division_is_supplied_from_duozhuang_not_from_its_hq() {
    let mut w = war();
    let (hill, dz) = (w.terrain.hq(Faction::Blue), town("垛庄"));
    w.units = vec![one(&w, "b74-1", UnitKind::Infantry, hill, 10.0), one(&w, "b74-2", UnitKind::Infantry, dz, 10.0), one(&w, "b25-", UnitKind::Infantry, dz, 10.0)];
    w.pending.clear();
    w.ai_external = true;
    w.advance();
    assert!(w.units[0].supply < 10.0, "师部不是仓库");
    assert_eq!(w.units[1].supply, 100.0, "垛庄能补满");
    assert!(w.units[2].supply < 10.0, "25 师有自己的补给点，不吃 74 师的");
}

#[test]
fn losing_duozhuang_cuts_supply_and_retaking_it_restores() {
    let mut w = war();
    let dz = town("垛庄");
    let mut us = vec![one(&w, "b74-1", UnitKind::Infantry, dz.neighbors()[0], 10.0), one(&w, "b74-", UnitKind::Transport, dz.neighbors()[1], 0.0)];
    // 其余 74 师的连留在原地，免得一开局就判全歼
    let first = us[0].id.clone();
    us.extend(w.units.iter().filter(|u| u.id.starts_with("b74-") && u.kind == UnitKind::Infantry && u.id != first).cloned());
    w.units = us;
    w.pending.clear();
    let k = w.tiles.iter().position(|t| t.pos == dz).unwrap();
    assert!(w.depot_open(c().depots.iter().find(|d| d.prefix == "b74-").unwrap()));
    w.tiles.set_controller(k, Faction::Red);
    for _ in 0..3 { w.advance(); }
    assert!(w.winner.is_none() && w.units[..2].iter().all(|u| u.supply < 10.0), "垛庄丢了还能补给");
    assert!(w.logs.iter().any(|l| l.contains("【补给点失守】") && l.contains("垛庄")), "没写进战报");
    w.tiles.set_controller(k, Faction::Blue);
    w.advance();
    assert_eq!(w.units[0].supply, 100.0);
    assert!(w.logs.iter().any(|l| l.contains("【补给点夺回】")));
}

#[test]
fn every_depot_is_reachable_and_every_unit_has_one() {
    let w = war();
    for u in w.units.iter().chain(w.pending.iter().map(|p| &p.1)) {
        let d: Vec<_> = c().depots_of(u.faction, &u.id).collect();
        assert!(!d.is_empty(), "{} 没有补给点", u.name);
        assert!(d.iter().any(|d| w.terrain.connected(u.pos, at(d.at.0, d.at.1))));
    }
    assert!(c().depots.iter().all(|d| w.depot_open(d)), "开局补给点都开着");
}

#[test]
fn relief_troops_do_not_flee_into_the_pocket() {
    let w = war();
    let relief = w.units.iter().find(|u| u.id.starts_with("b25-")).unwrap();
    let own = w.units.iter().find(|u| u.id.starts_with("b74-")).unwrap();
    assert_ne!(w.home(relief), w.terrain.hq(Faction::Blue));
    assert_eq!(w.home(own), w.terrain.hq(Faction::Blue));
}

/// 圈里还有地方退就不投降；挤得没有一格不挨敌人才投降
#[test]
fn routed_companies_rally_inside_the_pocket() {
    let run = |far: i32| {
        let mut w = small(60);
        let hill = w.terrain.hq(Faction::Blue);
        let red = war().units.iter().find(|u| u.faction == Faction::Red && u.kind == UnitKind::Infantry).unwrap().clone();
        w.units.retain(|u| u.id.starts_with("b74-"));
        for (k, p) in w.tiles.iter().map(|t| t.pos).filter(|&p| hex_distance(p, hill) == far).collect::<Vec<_>>().into_iter().enumerate() {
            w.units.push(Unit { id: format!("r99-{k:02}"), pos: p, ..red.clone() });
        }
        w.units[0].morale = 0.0;
        let id = w.units[0].id.clone();
        w.routing.insert(id.clone());
        w.rebuild_occupancy();
        assert!(w.is_routing(&id));
        w.advance();
        w.surrendered[0]
    };
    assert_eq!(run(4), 0, "圈里有空地，不该投降");
    assert_eq!(run(1), 1, "四面贴着敌人，没有退路");
}

/// 两家专用 AI 打 10 小时：74 师基本完整地收进阵地，解放军已经围上来
#[test]
fn both_campaign_ais_play_their_part() {
    use project571_rs::arena::{brain_by_id, fogged_world};
    let mut w = war();
    let (mut b, mut r) = (brain_by_id("ai-解围").unwrap(), brain_by_id("ai-围歼").unwrap());
    for _ in 0..160 {
        let ob = b.plan(&mut fogged_world(&w, Faction::Blue, 1), Faction::Blue);
        let or = r.plan(&mut fogged_world(&w, Faction::Red, 2), Faction::Red);
        assert!(w.apply_orders(Faction::Blue, &ob).is_empty());
        w.apply_orders(Faction::Red, &or);
        w.advance();
    }
    let hill = w.terrain.hq(Faction::Blue);
    let own: Vec<_> = w.units.iter().filter(|u| u.id.starts_with("b74-") && is_combat(u.kind)).collect();
    let all: usize = c().groups.iter().filter(|g| g.id.starts_with("b74-") && is_combat(g.kind)).map(|g| g.n).sum();
    let home = own.iter().filter(|u| hex_distance(u.pos, hill) <= 18).count();
    assert!(own.len() * 10 > all * 8 && home * 10 > own.len() * 9, "74 师没收拢：{all} 连剩 {}，收拢 {home}", own.len());
    assert!(w.units.iter().filter(|u| u.faction == Faction::Red && hex_distance(u.pos, hill) <= 16).count() > 100, "解放军没围上来");
}

/// 合围时就在 74 师身边的友军自己也被圈住了，出路重新打开不算它们解围
#[test]
fn friends_already_inside_are_not_a_relief() {
    let mut w = ringed();
    let hill = w.terrain.hq(Faction::Blue);
    for u in w.units.iter_mut().filter(|u| u.faction == Faction::Blue && !u.id.starts_with("b74-")) { u.pos = hill }
    w.cut = CUT_TICKS - 1;
    w.advance();
    assert!(w.cut == CUT_TICKS && w.trapped.len() == LINK_UNITS);
    w.units.retain(|u| u.faction == Faction::Blue);
    w.rebuild_occupancy();
    for _ in 0..5 { w.advance(); }
    assert_eq!((w.linked, w.winner), (0, None));
}
