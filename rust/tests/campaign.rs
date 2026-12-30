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
    assert_eq!((n(&w, Faction::Blue, UnitKind::Infantry), n(&w, Faction::Blue, UnitKind::Artillery), n(&w, Faction::Red, UnitKind::Infantry)), (7, 2, 6));
    for u in &w.units {
        assert_ne!(w.terrain.ground(u.pos), WATER, "{} 掉进水里", u.name);
    }
    for _ in 0..31 {
        w.advance();
    }
    assert_eq!(n(&w, Faction::Blue, UnitKind::Infantry), 7, "05:00 之前西路没到");
    w.advance();
    assert_eq!(wz().clock(w.tick), "4月19日 05:00");
    assert_eq!(n(&w, Faction::Blue, UnitKind::Infantry), 11);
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
