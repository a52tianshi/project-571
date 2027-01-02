//! 停战和结盟：谈、续、毁约，打不打得着、进不进得去、插不插得了旗。
use project571_rs::court::SNUB_DAYS;
use project571_rs::engine::*;
use project571_rs::grand::*;
use project571_rs::nation::Nation;
use project571_rs::pact::*;
use std::sync::OnceLock;

fn map() -> &'static Nation {
    static MAP: OnceLock<Nation> = OnceLock::new();
    MAP.get_or_init(|| Nation::load_war("data/zhejiang.map").unwrap())
}

fn game() -> Grand {
    Grand::new(map(), 1)
}

fn town(g: &Grand, name: &str) -> usize {
    g.sites.iter().position(|s| s.name == name).unwrap()
}

/// 军阀 `k` 的一个营，第一个连摆在 `at`，别的都拿掉。
fn company(g: &mut Grand, k: u16, at: Axial) -> String {
    (g.lords[k as usize].industry, g.sites[k as usize].pool) = (1e6, 1e6);
    let b = g.deploy(k, k as usize, None).unwrap();
    let id = g.world.units.iter().find(|u| unit_battalion(&u.id) == b && u.kind == UnitKind::Infantry).unwrap().id.clone();
    g.world.units.retain(|u| unit_battalion(&u.id) != b || u.id == id);
    g.world.units.iter_mut().find(|u| u.id == id).unwrap().pos = at;
    g.regroup_now();
    id
}

fn sign(g: &mut Grand, a: u16, b: u16, ally: bool) {
    g.parley(a, b, ally).unwrap();
    g.treat(b, a, true, "").unwrap();
}

/// 谈成、不能重谈、到期前 5 天续约、到期作废；回绝以后要等几天
#[test]
fn terms_run_out_and_can_be_renewed() {
    let mut g = game();
    let (a, b, c) = (town(&g, "瑞安市") as u16, town(&g, "平阳县") as u16, town(&g, "乐清市") as u16);
    g.parley(a, b, false).unwrap();
    assert!(g.parley(a, b, false).is_err());
    g.treat(b, a, false, "").unwrap();
    assert!(g.cold(a, b) == SNUB_DAYS && g.parley(a, b, false).unwrap_err().contains("天后再谈"));
    sign(&mut g, b, a, false);
    assert!(g.pact(a, b).is_some_and(|p| !p.ally && p.left(g.world.tick) == PACT_DAYS));
    assert!(g.parley(b, a, false).unwrap_err().contains("到期前"));
    // 停战可以直接升成结盟
    sign(&mut g, b, a, true);
    assert!(g.pacts.len() == 1 && g.allies(a) == 1);
    g.world.tick += (PACT_DAYS - RENEW_DAYS) * DAY as i32;
    sign(&mut g, b, a, true);
    assert_eq!(g.pact(a, b).unwrap().left(g.world.tick), PACT_DAYS);
    g.world.tick += PACT_DAYS * DAY as i32;
    g.advance();
    assert!(g.pacts.is_empty());
    // 下属不能自己谈；归顺了别人，原来的约作废
    sign(&mut g, c, a, true);
    g.woo_for(b, c, 0.0, None).unwrap();
    g.answer(c, b, true, "").unwrap();
    assert!(g.pacts.is_empty() && g.parley(c, a, false).unwrap_err().contains("首领"));
}

/// 每家最多两个盟友
#[test]
fn at_most_two_allies() {
    let mut g = game();
    sign(&mut g, 0, 1, true);
    sign(&mut g, 0, 2, true);
    assert!(g.parley(0, 3, true).unwrap_err().contains("盟友"));
    assert!(g.parley(3, 0, true).unwrap_err().contains("盟友"));
    sign(&mut g, 0, 3, false);
}

/// 毁约：信用当场掉，一天以后才开战
#[test]
fn breaking_a_truce_takes_a_day() {
    let mut g = game();
    sign(&mut g, 0, 1, false);
    g.denounce(0, 1).unwrap();
    assert!(g.lords[0].trust == 100.0 - BREAK_TRUST && g.lords[1].trust == 100.0);
    assert!(g.denounce(1, 0).is_err() && g.parley(1, 0, false).is_err());
    for _ in 0..DAY as i32 - 1 {
        g.advance();
    }
    assert_eq!(g.pacts.len(), 1);
    g.advance();
    assert!(g.pacts.is_empty());
}

/// 挨着站：交战会掉兵，停战不掉；停战的格子进不去，盟友的能进
#[test]
fn truce_stops_the_shooting_and_allies_may_pass() {
    for (pact, hurt, pass) in [(None, true, false), (Some(false), false, false), (Some(true), false, true)] {
        let mut g = game();
        let (a, b) = (town(&g, "瑞安市") as u16, town(&g, "平阳县") as u16);
        g.world.units.clear();
        let at = g.sites[a as usize].at;
        let next = at.neighbors()[0];
        let (x, y) = (company(&mut g, a, at), company(&mut g, b, next));
        g.world.units.retain(|u| u.id == x || u.id == y);
        if let Some(ally) = pact {
            sign(&mut g, a, b, ally);
        }
        g.world.apply_orders(Faction(b), &[Order { unit: y.clone(), path: Some(vec![at]), ..Default::default() }]);
        for _ in 0..8 {
            g.world.advance();
        }
        let of = |id: &str| g.world.units.iter().find(|u| u.id == id).unwrap();
        let full = tpl(UnitKind::Infantry).max_strength;
        assert_eq!(of(&x).strength < full, hurt, "{pact:?}");
        assert_eq!(of(&y).pos == at, pass, "{pact:?}");
        // 画面上照样看得见对方
        assert_eq!(g.world.visible_foes(Faction(a)).len(), 1);
    }
}

/// 盟友在城里不算外人：不插旗；敌人进城时，盟友守着他就插不了旗；散伙以后不挤在一格
#[test]
fn allies_hold_the_town_together() {
    let mut g = game();
    let (a, b, c) = (town(&g, "瑞安市") as u16, town(&g, "平阳县") as u16, town(&g, "乐清市") as u16);
    let at = g.sites[a as usize].at;
    g.world.units.clear();
    let home = |g: &Grand, k: u16| g.sites[k as usize].at;
    let (pa, pb, pc) = (home(&g, a), home(&g, b), home(&g, c));
    let (x, y, z) = (company(&mut g, a, pa), company(&mut g, b, pb), company(&mut g, c, pc));
    let men = g.world.units.clone();
    // 只留这几个连，各就各位
    let put = |g: &mut Grand, who: &[(&String, Axial)]| {
        g.world.units = who.iter().map(|(id, p)| Unit { pos: *p, ..men.iter().find(|u| u.id == **id).unwrap().clone() }).collect();
        g.world.rebuild_occupancy();
    };
    sign(&mut g, a, b, true);
    put(&mut g, &[(&y, at)]);
    g.advance();
    let s = &g.sites[a as usize];
    assert!(s.flag.is_none() && !s.contested && !s.invaded);
    put(&mut g, &[(&y, at), (&z, at.neighbors()[0])]);
    g.advance();
    assert!(g.sites[a as usize].contested && g.sites[a as usize].flag.is_none());
    // 甲和盟友站在同一格，散了伙就分开
    put(&mut g, &[(&x, at), (&y, at)]);
    g.denounce(a, b).unwrap();
    g.world.tick += DAY as i32;
    g.advance();
    let pos = |id: &str| g.world.units.iter().find(|u| u.id == id).unwrap().pos;
    assert!(g.pacts.is_empty() && pos(&x) == at && pos(&y) != at);
}

/// 存档里有停战名单，读出来照样不打
#[test]
fn treaties_survive_saving() {
    let mut g = game();
    sign(&mut g, 0, 1, true);
    g.parley(2, 3, false).unwrap();
    let text = serde_json::to_string(&g.freeze()).unwrap();
    let h = Grand::thaw(map(), 1, serde_json::from_str(&text).unwrap()).unwrap();
    assert!(h.pacts == g.pacts && h.bids == g.bids);
}
