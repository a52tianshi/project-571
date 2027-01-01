//! 独立、倒戈、叛乱：怨气怎么记，反了以后县、兵、税怎么分。
use project571_rs::engine::*;
use project571_rs::grand::*;
use project571_rs::nation::Nation;
use project571_rs::revolt::*;
use std::sync::OnceLock;

fn game() -> Grand {
    static MAP: OnceLock<Nation> = OnceLock::new();
    Grand::new(MAP.get_or_init(|| Nation::load_war("data/zhejiang.map").unwrap()), 7)
}

fn town(g: &Grand, name: &str) -> usize {
    g.sites.iter().position(|s| s.name == name).unwrap()
}

/// 平白给 `k` 一个营，整营放进第 `i` 个县的控制区。
fn troop(g: &mut Grand, k: u8, i: usize) -> u16 {
    let old = (g.lords[k as usize].industry, g.sites[i].pool);
    (g.lords[k as usize].industry, g.sites[i].pool) = (1e5, 1e5);
    // 部署要在自己收税的县
    let (lord, owner) = (g.sites[i].lord, g.sites[i].owner);
    (g.sites[i].lord, g.sites[i].owner) = (k, g.head(k));
    let b = g.deploy(k, i, Some(0)).unwrap();
    (g.sites[i].lord, g.sites[i].owner) = (lord, owner);
    (g.lords[k as usize].industry, g.sites[i].pool) = old;
    let zone = g.sites[i].zone.clone();
    for (n, u) in g.world.units.iter_mut().filter(|u| unit_battalion(&u.id) == b).enumerate() {
        u.pos = zone[n % zone.len()];
    }
    g.world.rebuild_occupancy();
    b
}

/// 收编：`who` 归顺 `head`，过了冷却期。
fn join(g: &mut Grand, head: u8, who: u8) {
    g.woo(head, who, 0.0).unwrap();
    g.answer(who, head, true, "").unwrap();
    g.lords[who as usize].moved = None;
}

fn midnight(g: &mut Grand) {
    loop {
        g.advance();
        if (g.world.tick + MIDNIGHT) % DAY as i32 == 0 {
            return;
        }
    }
}

/// 最小局：两个势力、两层军阀、三个县。张军阀倒戈：有他的营的县换旗，有原势力兵的、只有保安团的不换，税存起来。
#[test]
fn turning_coat_splits_the_counties() {
    let mut g = game();
    let (red, blue) = (town(&g, "瑞安市") as u8, town(&g, "乐清市") as u8);
    let zhang = town(&g, "平阳县") as u8;
    let (a, b, c) = (zhang as usize, town(&g, "苍南县"), town(&g, "龙港市"));
    join(&mut g, red, zhang);
    for i in [b, c] {
        (g.sites[i].owner, g.sites[i].lord) = (Faction(red), zhang);
    }
    g.world.units.retain(|u| !is_militia(u) || ![b, c].contains(&((unit_battalion(&u.id) - MILITIA) as usize)));
    let x = troop(&mut g, zhang, a);
    let y = troop(&mut g, zhang, b);
    let z = troop(&mut g, red, b);
    g.lords[zhang as usize].grudge = 80.0;
    assert_eq!(g.taxed(c), Some(zhang));
    g.woo(blue, zhang, 0.0).unwrap();
    g.answer(zhang, blue, true, "").unwrap();
    assert_eq!(g.lords[zhang as usize].up, Some(blue));
    assert_eq!((g.sites[a].owner, g.sites[b].owner, g.sites[c].owner), (Faction(blue), Faction(red), Faction(red)));
    assert_eq!((g.taxed(a), g.taxed(b), g.taxed(c)), (Some(zhang), None, None), "没换旗的县税存起来");
    assert_eq!((g.sites[a].law, g.sites[a].lord), (TOKEN, zhang));
    assert_eq!((g.lords[zhang as usize].grudge, g.lords[zhang as usize].trust), (JOIN_GRUDGE, 80.0));
    let side = |g: &Grand, n: u16| g.world.units.iter().filter(|u| unit_battalion(&u.id) == n).map(|u| u.faction).collect::<std::collections::HashSet<_>>();
    assert_eq!((side(&g, x), side(&g, y), side(&g, z)), ([Faction(blue)].into(), [Faction(blue)].into(), [Faction(red)].into()));
    // 没有两家挤在一格的
    let mut on = std::collections::HashMap::new();
    for u in &g.world.units {
        assert_eq!(*on.entry(u.pos).or_insert(u.faction), u.faction);
    }
    let j = g.joined.last().unwrap();
    assert_eq!((j.how, j.old, j.head, j.towns), (How::Turn, red, blue, 1));
    // 10 天内不能再换
    assert!(g.secede(zhang).unwrap_err().contains("10 天"));
    // 税一直存着；县归了蓝方，下次结税全发给他
    midnight(&mut g);
    midnight(&mut g);
    let held = g.sites[c].tax;
    assert!(held > g.sites[c].ind);
    g.sites[c].owner = Faction(blue);
    g.regroup_now();
    midnight(&mut g);
    assert!(g.sites[c].tax < 1.0 && g.lords[zhang as usize].got > held * 0.9);
}

/// 独立要有兵；手下恨他的留在原势力，别的跟着走
#[test]
fn seceding_and_who_follows() {
    let mut g = game();
    let (top, mid) = (town(&g, "瑞安市") as u8, town(&g, "平阳县") as u8);
    let (low, sore) = (town(&g, "苍南县") as u8, town(&g, "龙港市") as u8);
    join(&mut g, mid, low);
    join(&mut g, mid, sore);
    join(&mut g, top, mid);
    assert!(g.secede(top).is_err(), "首领没有上级");
    assert!(g.secede(mid).unwrap_err().contains("没有嫡系"));
    for k in [mid, low, sore] {
        troop(&mut g, k, k as usize);
    }
    g.lords[sore as usize].grudge = STAY;
    g.secede(mid).unwrap();
    assert_eq!((g.head(mid), g.head(low), g.head(sore)), (Faction(mid), Faction(mid), Faction(top)));
    assert_eq!(g.lords[sore as usize].up, Some(top));
    let own = |i: u8| g.sites[i as usize].owner;
    assert_eq!((own(mid), own(low), own(sore), own(top)), (Faction(mid), Faction(mid), Faction(top), Faction(top)));
    assert_eq!((g.joined.last().unwrap().how, g.joined.last().unwrap().towns), (How::Secede, 2));
    for _ in 0..40 {
        g.advance();
    }
    assert!(!g.lords[mid as usize].out);
}

/// 两个人立了誓，下一个零点一起反，推营多的当首领；一个人立誓等不到同伙就作罢
#[test]
fn sworn_lords_rise_together() {
    let mut g = game();
    let top = town(&g, "瑞安市") as u8;
    let (a, b) = (town(&g, "平阳县") as u8, town(&g, "苍南县") as u8);
    for k in [a, b] {
        join(&mut g, top, k);
        troop(&mut g, k, k as usize);
    }
    troop(&mut g, b, b as usize);
    g.swear(a, true).unwrap();
    midnight(&mut g);
    assert_eq!(g.head(a), Faction(top), "一个人不成事");
    g.swear(b, true).unwrap();
    assert_eq!(g.head(b), Faction(top), "要等零点");
    midnight(&mut g);
    assert_eq!((g.lords[b as usize].up, g.lords[a as usize].up), (None, Some(b)));
    assert_eq!((g.sites[a as usize].owner, g.sites[b as usize].owner), (Faction(b), Faction(b)));
    assert_eq!(g.joined.iter().filter(|j| j.how == How::Revolt).count(), 2);
    let mut g = game();
    join(&mut g, top, a);
    troop(&mut g, a, a as usize);
    g.swear(a, true).unwrap();
    for _ in 0..=OATH_DAYS {
        midnight(&mut g);
    }
    midnight(&mut g);
    assert!(g.lords[a as usize].oath.is_none() && g.head(a) == Faction(top));
}

/// 怨气：重税天天涨，轻税慢慢消，拨款消气但一天有上限，求减税没回音更恨
#[test]
fn grudges_add_up() {
    assert_eq!([1.0, 10.0, 20.0, 30.0, 50.0, 75.0, 100.0].map(tax_grudge), [0.0, 0.0, 0.5, 1.0, 4.0, 6.0, 8.0]);
    let mut g = game();
    let (top, a) = (town(&g, "瑞安市") as u8, town(&g, "平阳县") as u8);
    join(&mut g, top, a);
    let i = a as usize;
    let now = |g: &Grand| g.lords[i].grudge;
    assert_eq!(now(&g), JOIN_GRUDGE);
    g.sites[i].law = 50;
    midnight(&mut g);
    assert_eq!(now(&g), JOIN_GRUDGE + 4.0);
    g.plead(a).unwrap();
    assert!(g.plead(a).is_err());
    for _ in 0..=PLEA_DAYS {
        midnight(&mut g);
    }
    assert_eq!(now(&g), JOIN_GRUDGE + 4.0 * (PLEA_DAYS + 2) as f64 + 10.0);
    assert!(g.lords[i].plea.is_none());
    let was = now(&g);
    g.lords[top as usize].industry = 1e5;
    g.give(top, a, COST_IND).unwrap();
    assert_eq!(now(&g), was - 5.0);
    g.give(top, a, 10.0 * COST_IND).unwrap();
    assert_eq!(now(&g), was - 10.0, "一天最多消 10");
    // 减税马上见效，加税一点点来
    g.plead(a).unwrap();
    g.set_law(top, i, 30).unwrap();
    assert!((now(&g) - (was - 24.0)).abs() < 1e-9 && g.lords[i].plea.is_none());
    assert!(g.set_law(top, i, 31).is_err());
}
