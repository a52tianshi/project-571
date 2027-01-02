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
fn troop(g: &mut Grand, k: u16, i: usize) -> u16 {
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
fn join(g: &mut Grand, head: u16, who: u16) {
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
    let (red, blue) = (town(&g, "瑞安市") as u16, town(&g, "乐清市") as u16);
    let zhang = town(&g, "平阳县") as u16;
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
    let (top, mid) = (town(&g, "瑞安市") as u16, town(&g, "平阳县") as u16);
    let (low, sore) = (town(&g, "苍南县") as u16, town(&g, "龙港市") as u16);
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
    let own = |i: u16| g.sites[i as usize].owner;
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
    let top = town(&g, "瑞安市") as u16;
    let (a, b) = (town(&g, "平阳县") as u16, town(&g, "苍南县") as u16);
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
    let (top, a) = (town(&g, "瑞安市") as u16, town(&g, "平阳县") as u16);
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
    // 10 天里只能求一次；减税马上见效，加税一点点来
    assert!(g.plead(a).unwrap_err().contains("只能请求一次"));
    g.set_law(top, i, 30).unwrap();
    assert!((now(&g) - (was - 24.0)).abs() < 1e-9 && g.lords[i].plea.is_none());
    assert!(g.set_law(top, i, 31).is_err());
}

/// 128 个位子满了：新人顶替后来提拔、又早已下野的；有税籍的不动
#[test]
fn newcomers_take_over_empty_seats() {
    let mut g = game();
    let me = town(&g, "瑞安市") as u16;
    while g.lords.len() < MAX_LORDS {
        let mut l = Lord::default();
        (l.person, l.out, l.beaten) = ("旧人".into(), true, Some(me));
        g.lords.push(l);
    }
    g.sites[3].lord = 80;
    assert_eq!(g.vacant(), Some(81));
    let b = troop(&mut g, me, me as usize);
    let k = g.appoint(me, me as usize, b, None, LAW).unwrap();
    assert!(k == 81 && g.lords.len() == MAX_LORDS);
    let l = &g.lords[81];
    assert!(l.person != "旧人" && l.up == Some(me) && !l.out && l.beaten.is_none());
}

/// 派人时当场定税率：讲好 100% 的县算首领直辖，他不为税记仇，但中央不发军饷就记
#[test]
fn terms_are_set_when_a_county_is_handed_out() {
    let mut g = game();
    let (me, i, j) = (town(&g, "瑞安市") as u16, town(&g, "瑞安市"), town(&g, "平阳县"));
    let b = troop(&mut g, me, i);
    assert!(g.appoint(me, i, b, None, 0).is_err() && g.appoint(me, i, b, None, 101).is_err());
    let k = g.appoint(me, i, b, None, FULL).unwrap();
    assert!(g.sites[i].law == FULL && g.is_direct(i));
    g.sites[j].owner = Faction(me);
    g.regroup_now();
    g.reassign(me, j, k, 40).unwrap();
    assert!(g.sites[j].law == 40 && !g.is_direct(j));
    g.lords[k as usize].industry = 1e5;
    midnight(&mut g);
    assert!(!g.lords[k as usize].why.contains_key("税重") && !g.lords[k as usize].why.contains_key("欠饷"));
    g.lords[k as usize].industry = 0.0;
    g.sites[j].tax = 0.0;
    (g.sites[j].law, g.sites[j].deal) = (FULL, 40);
    midnight(&mut g);
    let why = &g.lords[k as usize].why;
    assert!((why["税重"] - (8.0 - tax_grudge(40.0)) / 2.0).abs() < 1e-9 && why["欠饷"] == UNPAID);
}

/// 谁打下来归谁：下属有空位就当场归他，税率 30%；满了由他派给自己的下属；首领抢走，他记仇
#[test]
fn spoils_go_to_whoever_took_the_town() {
    let mut g = game();
    let (boss, mid) = (town(&g, "瑞安市") as u16, town(&g, "平阳县") as u16);
    join(&mut g, boss, mid);
    let (a, b, c) = (town(&g, "乐清市"), town(&g, "苍南县"), town(&g, "永嘉县"));
    let fall = |g: &mut Grand, i: usize| {
        g.world.units.retain(|u| u.faction == Faction(boss));
        troop(g, mid, i);
        g.sites[i].flag = Some((Faction(boss), FLAG_TICKS - 1));
        g.advance();
        assert!(g.sites[i].owner == Faction(boss) && g.sites[i].won == Some(mid));
    };
    fall(&mut g, a);
    assert!(g.taxed(a) == Some(mid) && g.sites[a].law == LAW && g.can_reassign(boss));
    // 名下满了：先空着，由他处置
    for i in [town(&g, "龙港市"), town(&g, "文成县")] {
        (g.sites[i].owner, g.sites[i].lord) = (Faction(boss), mid);
    }
    assert_eq!(g.holds(mid), MAX_SITES);
    let x = troop(&mut g, mid, mid as usize);
    fall(&mut g, b);
    assert!(g.taxed(b).is_none() && g.prize(b) == Some(mid));
    assert!(g.reassign(mid, b, boss, LAW).unwrap_err().contains("自己的下属") && g.reassign(mid, b, mid, LAW).unwrap_err().contains("4 个县"));
    // 提拔一个自己的下属；上级定的税率不能往下压
    assert!(g.appoint(mid, a, x, None, LAW - 1).unwrap_err().contains("往下压"));
    let low = g.appoint(mid, a, x, None, LAW).unwrap();
    assert!(g.reassign(mid, b, low, LAW - 1).is_err());
    g.reassign(mid, b, low, LAW).unwrap();
    assert!(g.taxed(b) == Some(low) && g.head(low) == Faction(boss));
    // 首领抢先派给自己
    (g.sites[a].owner, g.sites[a].lord) = (Faction(boss), mid);
    fall(&mut g, c);
    assert_eq!(g.prize(c), Some(mid));
    let sore = g.lords[mid as usize].grudge;
    g.reassign(boss, c, boss, FULL).unwrap();
    assert!((g.lords[mid as usize].grudge - sore - 15.0).abs() < 1e-9 && g.lords[mid as usize].why.contains_key("战果被拿走"));
}

/// 下野的人重新上任，参谋从头想：不接着办上一任没办完的事
#[test]
fn a_new_term_starts_with_a_clean_desk() {
    let mut g = game();
    let (me, i, who) = (town(&g, "瑞安市") as u16, town(&g, "瑞安市"), town(&g, "平阳县") as u16);
    let mut staff = Vec::new();
    enlist(&mut staff, &mut g);
    let old = troop(&mut g, who, who as usize);
    let goal = g.sites[i].at;
    assert_eq!(staff[who as usize].send(&mut g, &[old], goal), 1);
    enlist(&mut staff, &mut g);
    assert_eq!(staff[who as usize].goal_of(old), Some(goal), "没换人就不该清");
    g.lords[who as usize].out = true;
    let b = troop(&mut g, me, i);
    g.appoint(me, i, b, Some(who), FULL).unwrap();
    enlist(&mut staff, &mut g);
    assert_eq!(staff[who as usize].goal_of(old), None);
}
