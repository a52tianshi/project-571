//! 收编和指令：开价、答复、改旗、象征性上缴；差事只给直属下属。
use project571_rs::court::*;
use project571_rs::engine::*;
use project571_rs::grand::*;
use project571_rs::nation::Nation;
use std::sync::OnceLock;

fn game() -> Grand {
    static MAP: OnceLock<Nation> = OnceLock::new();
    Grand::new(MAP.get_or_init(|| Nation::load_war("data/zhejiang.map").unwrap()), 7)
}

fn town(g: &Grand, name: &str) -> usize {
    g.sites.iter().position(|s| s.name == name).unwrap()
}

/// 答应归顺：县、保安团、嫡系一起改旗，礼金到账，上缴 1% 而且 10 天内不能改
#[test]
fn joining_brings_towns_troops_and_a_token_tax() {
    let mut g = game();
    let (a, b) = (town(&g, "瑞安市"), town(&g, "平阳县"));
    let (me, he) = (a as u16, b as u16);
    g.lords[a].industry = 5000.0;
    g.lords[b].industry = COST_IND;
    g.sites[b].pool = COST_MEN;
    let bat = g.deploy(he, b, Some(0)).unwrap();
    g.woo(me, he, 2000.0).unwrap();
    assert_eq!(g.lords[a].industry, 5000.0, "答应了才付钱");
    assert!(g.woo(me, he, 0.0).is_err(), "不能连着开价");
    g.answer(he, me, true, "").unwrap();
    assert_eq!((g.lords[a].industry, g.lords[b].industry), (3000.0, 2000.0));
    assert_eq!((g.lords[b].up, g.sites[b].owner, g.taxed(b), g.sites[b].law), (Some(me), Faction(me), Some(he), TOKEN));
    assert!(g.set_law(me, b, 50).is_err(), "刚归顺，10 天内不能加税");
    assert!(g.world.units.iter().filter(|u| unit_battalion(&u.id) == bat || unit_battalion(&u.id) == MILITIA + b as u16).all(|u| u.faction == Faction(me)));
    assert!(g.world.units.iter().all(|u| u.faction != Faction(he)));
    let d = g.daily();
    assert!((d[b][1] - g.sites[b].ind * 0.01).abs() < 1e-9, "上缴 1%");
    for _ in 0..30 {
        g.advance();
    }
    assert!(!g.lords[b].out && g.sites[b].owner == Faction(me));
}

/// 回绝了几天内不能再谈；没人理的价码会作废；有上级的、在野的都不能收编
#[test]
fn refusals_and_bad_offers() {
    let mut g = game();
    let (me, he, c) = (town(&g, "瑞安市") as u16, town(&g, "平阳县") as u16, town(&g, "苍南县") as u16);
    assert!(g.woo(me, he, 1.0).is_err(), "金库是空的");
    assert!(g.woo(me, he, f64::NAN).is_err());
    assert!(g.woo(me, me, 0.0).is_err() && g.woo(me, 200, 0.0).is_err());
    g.woo(me, he, 0.0).unwrap();
    g.answer(he, me, false, "你还不够强").unwrap();
    assert!(g.woo(me, he, 0.0).is_err());
    assert_eq!(g.snubbed(me, he), SNUB_DAYS);
    g.woo(me, c, 0.0).unwrap();
    for _ in 0..OFFER_DAYS * DAY as i32 + 1 {
        g.advance();
    }
    assert!(g.offers.is_empty() && g.snubbed(me, c) > 0);
    (g.lords[c as usize].up, g.lords[c as usize].moved) = (Some(he), Some(g.world.tick));
    assert!(g.woo(town(&g, "文成县") as u16, c, 0.0).is_err(), "刚换过旗的，10 天内不能策反");
    assert!(g.woo(c, me, 0.0).is_err(), "只有首领能出面");
}

/// 直属名额满了，新人挂到有空位的下属名下
#[test]
fn a_full_lord_hands_newcomers_down() {
    let mut g = game();
    for k in 1..=MAX_SUBS as u16 {
        g.woo(0, k, 0.0).unwrap();
        g.answer(k, 0, true, "").unwrap();
    }
    g.woo(0, 9, 0.0).unwrap();
    g.answer(9, 0, true, "").unwrap();
    let up = g.lords[9].up.unwrap();
    assert!((1..=MAX_SUBS as u16).contains(&up));
    assert_eq!(g.head(9), Faction(0));
    // 差事、拨工业都只能给直属下属
    let i = (0..80).find(|&i| g.sites[i].owner != Faction(0)).unwrap();
    assert!(g.order(0, 9, Some(Job::Take(i))).is_err(), "不能越级");
    g.order(up, 9, Some(Job::Take(i))).unwrap();
    assert!(g.order(up, 9, Some(Job::Hold(i))).is_err());
    g.reply(9, Reply::No, "不去").unwrap();
    assert_eq!(g.lords[9].task.as_ref().unwrap().reply, Reply::No);
    g.lords[0].industry = 100.0;
    assert!(g.give(0, 9, 50.0).is_err() && g.give(0, 1, 500.0).is_err() && g.give(0, 1, -5.0).is_err());
    g.give(0, 1, 60.0).unwrap();
    assert_eq!((g.lords[0].industry, g.lords[1].industry), (40.0, 60.0));
    // 县打下来了，差事就了结
    g.sites[i].owner = Faction(0);
    g.advance();
    assert!(g.lords[9].task.is_none());
}

/// 拨营：换了主人，营号不变
#[test]
fn a_battalion_can_be_handed_to_a_subordinate() {
    let mut g = game();
    g.woo(0, 1, 0.0).unwrap();
    g.answer(1, 0, true, "").unwrap();
    g.lords[0].industry = COST_IND;
    g.sites[0].pool = COST_MEN;
    let b = g.deploy(0, 0, Some(0)).unwrap();
    assert!(g.lend(0, 2, b).is_err(), "不是下属");
    g.lend(0, 1, b).unwrap();
    assert_eq!((g.battalions(0), g.battalions(1), g.bats[&b].lord), (0, 1, 1));
    assert!(g.lend(0, 1, b).is_err(), "已经不是自己的了");
}

/// 赢要直辖过半：名义上全归顺不算，税率 99% 也不算，100% 才算
#[test]
fn only_direct_rule_wins() {
    let mut g = game();
    for k in 1..80u16 {
        g.woo(0, k, 0.0).unwrap();
        g.answer(k, 0, true, "").unwrap();
    }
    assert!((g.shares()[0] - 1.0).abs() < 1e-9, "名义上已经统一");
    g.advance();
    assert!(g.world.winner.is_none());
    assert!(g.direct()[0] < 0.1);
    g.sites.iter_mut().for_each(|s| s.law = 99);
    g.advance();
    assert!(g.world.winner.is_none());
    // 一个县一个县地收到 100%，刚过半那一刻赢
    for i in 1..80 {
        g.sites[i].law = FULL;
        g.advance();
        assert_eq!(g.world.winner.is_some(), g.direct()[0] > WIN_DIRECT);
        if g.world.winner.is_some() {
            return assert!(i < 79 && g.world.win_reason.contains("直辖"));
        }
    }
    panic!("没有赢");
}
