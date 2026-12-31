//! 温州战役：水和城区、登陆时间表、胜负、时钟、协议。
use project571_rs::arena::{fogged_world, ServerMsg, WatchFrame};
use project571_rs::campaign::{by_id, Campaign, CITY, WATER};
use project571_rs::engine::*;
use project571_rs::wire::{take_frame, ServerDecoder, ServerEncoder};

fn wz() -> &'static Campaign {
    by_id("wenzhou1941").unwrap()
}

fn war() -> World {
    let mut w = World::new_campaign(wz(), 1, 2);
    w.ai_external = true;
    w
}

fn cell(c: i32, r: i32) -> Axial {
    offset_to_axial(c, r)
}

#[test]
fn clock_and_deadline_match_history() {
    let c = wz();
    assert_eq!(c.clock(c.start_tick), "4月19日 03:00");
    assert_eq!(c.clock(c.deadline), "4月20日 13:00");
    assert!(is_night(c.start_tick) && !is_night(c.deadline));
}

#[test]
fn order_of_battle_and_landings() {
    let mut w = war();
    let n = |w: &World, f: Faction, k: UnitKind| w.units.iter().filter(|u| u.faction == f && u.kind == k).count();
    assert_eq!((n(&w, Faction::Blue, UnitKind::Infantry), n(&w, Faction::Blue, UnitKind::Artillery), n(&w, Faction::Red, UnitKind::Infantry)), (8, 2, 53));
    for u in &w.units {
        assert_ne!(w.terrain.ground(u.pos), WATER, "{} 掉进水里", u.name);
    }
    for _ in 0..31 {
        w.advance();
    }
    assert_eq!(n(&w, Faction::Blue, UnitKind::Infantry), 8, "05:00 之前西路没到");
    w.advance();
    assert_eq!(wz().clock(w.tick), "4月19日 05:00");
    assert_eq!(n(&w, Faction::Blue, UnitKind::Infantry), 16);
    assert!(w.pending.is_empty());
}

#[test]
fn water_blocks_walking_but_not_sight_and_every_landing_reaches_the_city() {
    let mut w = war();
    let t = w.terrain.clone();
    let city = t.hq(Faction::Red);
    assert_eq!(t.ground(city), CITY);
    for g in wz().groups.iter().filter(|g| g.faction == Faction::Blue) {
        let from = cell(g.at.0, g.at.1);
        let path = w.find_route(from, Faction::Blue, city);
        assert_eq!(path.last(), Some(&city), "{} 走不到温州城", g.name);
        assert!(path.iter().all(|&p| t.ground(p) != WATER));
    }
    // 瓯江北岸隔着江，走不过去
    assert!(w.find_route(city, Faction::Red, cell(84, 36)).is_empty());
    let (a, b) = (0..86 * 90).map(|i| cell(i % 86, i / 86)).flat_map(|a| a.neighbors().map(|b| (a, b))).find(|&(a, b)| t.cell(a).is_some() && t.cell(b).is_some() && t.ground(a) != WATER && t.ground(b) == WATER).unwrap();
    assert!(t.cliff(a, b) && t.sees(a, b, 1));
}

#[test]
fn city_houses_cut_damage() {
    // 同样的近战，一次守城里、一次守平地：城里挨的伤害是七折
    let hit = |at: Axial| {
        let mut w = war();
        w.disable_variance = true;
        w.pending.clear();
        let mut atk = w.units.iter().find(|u| u.id == "b-inf-101").unwrap().clone();
        let mut def = w.units.iter().find(|u| u.id == "r-inf-101").unwrap().clone();
        def.pos = at;
        def.strength = 100.0;
        atk.pos = at.neighbors()[0];
        assert_eq!(w.terrain.height(atk.pos), w.terrain.height(def.pos));
        w.units = vec![atk, def];
        w.rebuild_occupancy();
        w.apply_orders(Faction::Blue, &[Order { unit: "b-inf-101".into(), path: Some(vec![at]), ..Default::default() }]);
        w.advance();
        100.0 - w.units.iter().find(|u| u.id == "r-inf-101").unwrap().strength
    };
    let w = war();
    let level = |p: Axial| w.terrain.height(p.neighbors()[0]) == w.terrain.height(p);
    let cells: Vec<Axial> = (0..86 * 90).map(|i| cell(i % 86, i / 86)).collect();
    let town = *cells.iter().find(|&&p| w.terrain.ground(p) == CITY && level(p) && !w.terrain.cliff(p, p.neighbors()[0])).unwrap();
    let field = cell(40, 42);
    assert!(level(field));
    let (a, b) = (hit(town), hit(field));
    assert!(b > 0.0 && (a / b - 0.7).abs() < 0.01, "城里 {a}，平地 {b}");
}

#[test]
fn city_falls_only_when_cleared_and_centre_taken() {
    let set = |blue_at: Axial, red_at: Axial| {
        let mut w = war();
        w.pending.clear();
        for u in &mut w.units {
            u.pos = if u.faction == Faction::Blue { blue_at } else { red_at };
        }
        w.units.retain(|u| u.id == "b-inf-101" || u.id == "r-inf-101");
        w.rebuild_occupancy();
        w.advance();
        w.winner
    };
    let w = war();
    let centre = w.terrain.hq(Faction::Red);
    let inside = (0..86 * 90).map(|i| cell(i % 86, i / 86)).find(|&p| w.terrain.ground(p) == CITY && hex_distance(p, centre) >= 2).unwrap();
    assert_eq!(set(centre, cell(31, 44)), Some(Faction::Blue));
    assert_eq!(set(centre, inside), None, "城里还有守军");
    assert_eq!(set(cell(60, 40), cell(31, 44)), None, "没占中心格");
}

#[test]
fn holding_past_history_wins_for_the_defender() {
    let mut w = war();
    w.tick = wz().deadline - 2;
    w.pending.clear();
    w.advance();
    assert_eq!(w.winner, None);
    w.advance();
    assert_eq!(w.winner, Some(Faction::Red));
}

#[test]
fn commanders_and_watchers_get_the_same_map() {
    let w = war();
    let local = fogged_world(&w, Faction::Red, 1);
    assert_eq!(local.terrain.hq(Faction::Red), w.terrain.hq(Faction::Red));
    assert!(local.units.iter().filter(|u| u.faction == Faction::Blue).all(|u| w.sees(Faction::Red, u.pos)), "只看得见视野里的日军");
    assert!(local.pending.is_empty(), "还没登陆的部队不能泄露给指挥官");
    let (mut enc, mut dec) = (ServerEncoder::new(), ServerDecoder::new());
    let mut b = enc.encode_frame(&WatchFrame { cols: 86, rows: 90, terrain: Some(w.terrain.clone()), ..Default::default() });
    let ServerMsg::Frame(f) = dec.decode(&take_frame(&mut b).unwrap().unwrap()).unwrap() else { panic!() };
    assert_eq!(f.terrain.as_deref(), Some(&*w.terrain));
}

#[test]
fn texts_use_the_campaign_wording() {
    let c = project571_rs::campaign::by_id("wenzhou1941").unwrap();
    assert_eq!(c.local("[第2天 03:00] 【红方投降】第1营 被蓝方围住"), "[4月19日 03:00] 【国军投降】第1营 被日军围住");
}

/// 两条公路全程不踩水田树林；步兵从登陆点到温州会顺着公路走
#[test]
fn roads_run_dry_through_the_paddies() {
    use project571_rs::campaign::PADDY;
    let mut w = war();
    let t = w.terrain.clone();
    let n = t.ground_map().iter().filter(|&&g| g == PADDY).count();
    assert!(n > 2000, "水田 {n} 格");
    let path = w.find_route(cell(17, 39), Faction::Blue, t.hq(Faction::Red));
    let wet = path.iter().filter(|&&p| t.ground(p) == PADDY).count();
    assert!(wet * 5 < path.len(), "{} 格里有 {wet} 格是水田", path.len());
}

/// 日军约 2500 人、国军约 8000 人（兵力 100 = 150 人），温州城防约千人
#[test]
fn headcount_matches_the_sources() {
    let men = |f: Faction, near: Option<Axial>| {
        let sum: f64 = wz().groups.iter().filter(|g| g.faction == f && is_combat(g.kind))
            .filter(|g| near.is_none_or(|p| hex_distance(p, cell(g.at.0, g.at.1)) <= 8 && g.zone == 0))
            // 炮兵满编也按 100 人一个连算
            .map(|g| g.n as f64 * if g.kind == UnitKind::Artillery { 100.0 } else { g.strength * 1.5 }).sum();
        sum
    };
    assert_eq!(men(Faction::Blue, None).round(), 2500.0);
    let red = men(Faction::Red, None);
    assert!((7800.0..=8200.0).contains(&red), "国军 {red}");
    let city = men(Faction::Red, Some(cell(71, 35)));
    assert!((600.0..1100.0).contains(&city), "城防 {city}");
}

#[test]
fn garrisons_stay_in_their_zone_and_live_off_local_stores() {
    let mut w = World::new_campaign(by_id("wenzhou1942").unwrap(), 1, 2);
    w.ai_external = true;
    let u = w.units.iter().find(|u| u.id == "r-inf-1601").unwrap().clone();
    let (c, r) = w.zone_of(&u).expect("永强保安团有防区");
    let city = w.terrain.hq(Faction::Red);
    let path = w.find_route(u.pos, Faction::Red, city);
    let no = w.apply_orders(Faction::Red, &[Order { unit: u.id.clone(), path: Some(path), ..Default::default() }]);
    assert!(no.iter().any(|m| m.contains("防区")), "{no:?}");
    for _ in 0..100 {
        w.advance();
    }
    let u = w.units.iter().find(|x| x.id == u.id).unwrap();
    assert!(hex_distance(u.pos, c) <= r && u.pos != c, "在防区里能动，出不去");
    assert_eq!(u.supply, INFANTRY.max_supply);
    let free = w.units.iter().find(|u| u.id == "r-inf-0101" || u.id == "r-inf-101").unwrap();
    assert!(w.zone_of(free).is_none());
}

#[test]
fn rivers_split_the_land() {
    let t = wz().terrain();
    let city = t.hq(Faction::Red);
    for (name, c, r, ok) in [("东山村", 15, 33, true), ("半浦", 33, 20, true), ("沙园城", 8, 32, false), ("瓯江北岸", 78, 35, false)] {
        assert_eq!(t.connected(cell(c, r), city), ok, "{name}");
    }
}

/// 日军 AI 不会隔着飞云江和南岸守军对峙一整天
#[test]
fn attackers_do_not_stall_at_the_river() {
    let mut w = war();
    let mut b = project571_rs::arena::brain_by_id("recon").unwrap();
    let mut r = project571_rs::arena::brain_by_id("ai-守城").unwrap();
    while w.tick < wz().start_tick + 320 && w.winner.is_none() {
        let o = b.plan(&mut fogged_world(&w, Faction::Blue, 5), Faction::Blue);
        let p = r.plan(&mut fogged_world(&w, Faction::Red, 6), Faction::Red);
        w.apply_orders(Faction::Blue, &o);
        w.apply_orders(Faction::Red, &p);
        w.advance();
    }
    let far = w.units.iter().filter(|u| u.faction == Faction::Blue && is_combat(u.kind)).filter(|u| axial_to_offset(u.pos).0 >= 40).count();
    assert!(far >= 6, "20 小时后只有 {far} 个连过了塘下以北");
}

/// 三个战役都要满足：部队落在陆地上、每路日军走得到城区、公路不下水也没有陡崖、地名在图内
#[test]
fn every_archived_campaign_still_runs() {
    for c in project571_rs::campaign::ALL {
        let t = c.terrain();
        let city = t.hq(Faction::Red);
        assert_eq!(t.ground(city), CITY, "{}", c.id);
        assert_eq!(c.heights().len() + c.ground().len(), 2 * (c.cols * c.rows) as usize);
        let mut ids = std::collections::HashSet::new();
        for g in c.groups {
            assert!(ids.insert(g.id), "{} 编号重复 {}", c.id, g.id);
            assert!(g.tick >= c.start_tick && g.tick < c.deadline);
            let p = cell(g.at.0, g.at.1);
            assert_ne!(t.ground(p), WATER, "{} {} 在水里", c.id, g.name);
            assert!(g.faction == Faction::Red || t.connected(p, city), "{} {} 走不到城区", c.id, g.name);
        }
        for &(n, x, y) in c.places {
            assert!(t.cell(cell(x, y)).is_some(), "{} {n}", c.id);
        }
        let mut w = World::new_campaign(c, 1, 2);
        for u in w.units.clone() {
            assert_ne!(w.terrain.ground(u.pos), WATER, "{} {}", c.id, u.name);
        }
        let from = c.groups[0].at;
        assert_eq!(w.find_route(cell(from.0, from.1), Faction::Blue, city).last(), Some(&city));
    }
}

#[test]
fn second_and_third_battles_follow_the_sources() {
    let men = |c: &Campaign, f: Faction| -> f64 { c.groups.iter().filter(|g| g.faction == f && is_combat(g.kind)).map(|g| g.n as f64 * if g.kind == UnitKind::Artillery { 100.0 } else { g.strength * 1.5 }).sum() };
    let c = by_id("wenzhou1942").unwrap();
    assert_eq!((c.clock(c.start_tick).as_str(), c.clock(c.deadline).as_str()), ("7月11日 05:00", "7月11日 22:30"));
    assert_eq!(men(c, Faction::Blue), 4000.0);
    let c = by_id("wenzhou1944").unwrap();
    assert_eq!((c.clock(c.start_tick).as_str(), c.clock(c.deadline).as_str()), ("9月8日 15:00", "9月9日 08:00"));
    assert_eq!(men(c, Faction::Blue), 8000.0);
}

/// 瓯江把两岸隔开（西边窄处也不漏）
#[test]
fn the_ou_river_is_closed_on_the_western_map() {
    let t = by_id("wenzhou1942").unwrap().terrain();
    let city = t.hq(Faction::Red);
    for (c, r) in [(30, 4), (35, 25), (63, 36)] {
        assert!(!t.connected(cell(c, r), city), "({c},{r}) 该隔着江");
    }
}

/// 行军令：没碰上敌人的日军沿路往城里走，不在渡口排队形；国军和第一次战役不受影响
#[test]
fn attackers_march_until_contact() {
    let c = by_id("wenzhou1942").unwrap();
    let mut w = World::new_campaign(c, 1, 2);
    w.ai_external = true;
    let city = w.terrain.hq(Faction::Red);
    let mut b = project571_rs::arena::brain_by_id("ai-claude").unwrap();
    let o = b.plan(&mut fogged_world(&w, Faction::Blue, 5), Faction::Blue);
    let n = o.iter().filter(|o| o.path.as_ref().is_some_and(|p| p.last() == Some(&city))).count();
    assert!(n >= 4, "只有 {n} 个连上路");
    assert_eq!(wz().march, 0);
}

/// 每场战役国军人数不低于日军、至少一半的连能机动；只有日军有伤害加成
#[test]
fn defenders_are_never_outnumbered() {
    for c in project571_rs::campaign::ALL {
        let men = |f: Faction| -> f64 { c.groups.iter().filter(|g| g.faction == f && is_combat(g.kind)).map(|g| g.n as f64 * if g.kind == UnitKind::Artillery { 100.0 } else { g.strength * 1.5 }).sum() };
        assert!(c.attack[1] == 1.0 && (1.0..=2.5).contains(&c.attack[0]), "{}：{:?}", c.id, c.attack);
        let red = |free: bool| -> usize { c.groups.iter().filter(|g| g.faction == Faction::Red && is_combat(g.kind) && (!free || g.zone == 0)).map(|g| g.n as usize).sum() };
        assert!(red(true) * 2 >= red(false), "{}：能机动 {} / {}", c.id, red(true), red(false));
        assert!(men(Faction::Red) >= men(Faction::Blue), "{}：国军 {} 日军 {}", c.id, men(Faction::Red), men(Faction::Blue));
    }
}

/// 开战时在位的守军有挖满的工事；日军和后来赶到的没有
#[test]
fn defenders_start_dug_in() {
    for c in project571_rs::campaign::ALL {
        let w = World::new_campaign(c, 1, 2);
        for u in w.units.iter().filter(|u| is_combat(u.kind)) {
            assert_eq!(u.entrench, if u.faction == Faction::Red { ENTRENCH_MAX } else { 0 }, "{} {}", c.id, u.name);
        }
    }
}
