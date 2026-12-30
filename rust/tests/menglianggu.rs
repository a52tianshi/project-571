//! 孟良崮：围歼对解围。
use project571_rs::campaign::{by_id, Campaign, ALL, CUT_TICKS, Goal, LINK_UNITS, ROCK};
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
fn it_is_a_draft_with_about_1400_counters() {
    assert!(ALL.iter().all(|x| x.id != "menglianggu"), "没做完，不进大厅");
    let n: usize = c().groups.iter().map(|g| g.n).sum();
    assert!((1350..1450).contains(&n), "{n}");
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

#[test]
fn relief_counts_only_after_being_cut_off_and_must_hold() {
    let Goal::Encircle { hold, .. } = c().goal else { panic!() };
    let mut w = small(60);
    let hill = w.terrain.hq(Faction::Blue);
    let join = |w: &mut World, p: Axial| for u in w.units.iter_mut().filter(|u| !u.id.starts_with("b74-")) { u.pos = p };
    // 开战就挨着：不算会师
    join(&mut w, hill);
    for _ in 0..hold + 5 { w.advance(); }
    assert_eq!(w.winner, None);
    // 切断 6 小时后再连上，保持 2 小时才算
    join(&mut w, offset_to_axial(5, 5));
    for _ in 0..CUT_TICKS { w.advance(); }
    join(&mut w, hill);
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
    w.tiles[k].controller = Faction::Red;
    for _ in 0..3 { w.advance(); }
    assert!(w.winner.is_none() && w.units[..2].iter().all(|u| u.supply < 10.0), "垛庄丢了还能补给");
    assert!(w.logs.iter().any(|l| l.contains("【补给点失守】") && l.contains("垛庄")), "没写进战报");
    w.tiles[k].controller = Faction::Blue;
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
