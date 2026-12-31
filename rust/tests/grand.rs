//! 大地图战争：资源点、归属、人力上限、手动部署、军团。用浙江地图（在 git 里）。
use project571_rs::engine::*;
use project571_rs::grand::*;
use project571_rs::nation::Nation;

fn game() -> Grand {
    Grand::new(&Nation::load("data/zhejiang.map").unwrap(), 7)
}

fn county(g: &Grand, name: &str) -> usize {
    g.sites.iter().position(|s| s.name == name && s.kind == Kind::Men).unwrap()
}

/// 每个县有人力点，11 个地级市各有一个工业点；开局双方资源接近一半
#[test]
fn every_county_and_city_is_on_the_map() {
    let g = game();
    let n = |k| g.sites.iter().filter(|s| s.kind == k).count();
    assert_eq!((n(Kind::Works), n(Kind::Men)), (11, 80));
    for name in ["温州市区", "瑞安市", "义乌市", "嵊泗县"] {
        county(&g, name);
    }
    assert!((g.share(Faction::Blue) - 0.5).abs() < 0.06, "{}", g.share(Faction::Blue));
    let units = |f| g.world.units.iter().filter(|u| u.faction == f).count() as f64;
    assert!((units(Faction::Blue) / units(Faction::Red) - 1.0).abs() < 0.2);
}

/// 没人下令就不会冒出新部队；人力攒到上限就停
#[test]
fn men_pile_up_to_the_cap_and_nothing_deploys_by_itself() {
    let mut g = game();
    g.world.units.retain(|u| u.id == "b0001-00");
    let i = county(&g, "瑞安市");
    g.sites[i].pool = g.sites[i].cap() - g.sites[i].yields / DAY * 1.5;
    for _ in 0..4 {
        g.advance();
    }
    assert_eq!(g.sites[i].pool, g.sites[i].cap());
    assert_eq!(g.world.units.len(), 1);
    assert!(g.industry[0] > 0.0);
}

/// 部署：扣附近各县的人力和全国工业，部队出现在县城旁边，编进指定军团
#[test]
fn deploying_spends_nearby_men_and_national_industry() {
    let mut g = game();
    let i = county(&g, "瑞安市");
    let f = g.sites[i].owner;
    let k = side_no(f);
    let corps = g.new_corps(f);
    assert!(g.deploy(f, i, Some(corps)).unwrap_err().contains("工业不够"));
    g.industry[k] = COST_IND + 1.0;
    let men = |g: &Grand| g.sites.iter().map(|s| s.pool).sum::<f64>();
    let (before, far) = (men(&g), g.sites[county(&g, "开化县")].pool);
    let b = g.deploy(f, i, Some(corps)).unwrap();
    assert!((before - men(&g) - COST_MEN).abs() < 1e-6);
    assert!((g.industry[k] - 1.0).abs() < 1e-6);
    assert_eq!(g.sites[county(&g, "开化县")].pool, far, "几百里外的县不出人");
    assert_eq!(g.corps_of[k][&b], corps);
    let new: Vec<&Unit> = g.world.units.iter().filter(|u| u.faction == f && unit_battalion(&u.id) == b).collect();
    assert_eq!(new.len(), BATTALION);
    assert!(new.iter().all(|u| hex_distance(u.pos, g.sites[i].at) < 20));
}

/// 敌占的县、附近人力不够、城外有敌军，都不能部署
#[test]
fn deploying_is_refused_when_it_should_be() {
    let mut g = game();
    let i = county(&g, "瑞安市");
    let f = g.sites[i].owner;
    g.industry = [1e6; 2];
    assert!(g.deploy(f.enemy(), i, Some(0)).is_err());
    let at = g.sites[i].at;
    let foe = g.world.units.iter().position(|u| u.faction != f).unwrap();
    let home = std::mem::replace(&mut g.world.units[foe].pos, at.neighbors()[0]);
    assert!(g.deploy(f, i, Some(0)).unwrap_err().contains("敌军"));
    g.world.units[foe].pos = home;
    for s in &mut g.sites {
        s.pool = 0.0;
    }
    assert!(g.deploy(f, i, Some(0)).unwrap_err().contains("人力不够"));
}

/// 归属：最后站上去的战斗部队说了算，走开以后还是他的；攒下的人力清空
#[test]
fn a_point_belongs_to_whoever_stood_on_it_last() {
    let mut g = game();
    let i = county(&g, "瑞安市");
    let (f, at) = (g.sites[i].owner, g.sites[i].at);
    let foe = g.world.units.iter().find(|u| u.faction != f && u.kind == UnitKind::Infantry).unwrap().id.clone();
    g.world.units.retain(|u| u.id == foe);
    g.world.units[0].pos = at;
    g.advance();
    assert_eq!(g.sites[i].owner, f.enemy());
    assert!(g.sites[i].pool < g.sites[i].yields);
    g.world.units[0].pos = at.neighbors()[0].neighbors()[0];
    g.advance();
    assert_eq!(g.sites[i].owner, f.enemy());
}

/// 参谋只替玩家行军，不替玩家部署；玩家派出去的营会到目标
#[test]
fn player_orders_move_a_battalion() {
    let mut g = game();
    let i = county(&g, "瑞安市");
    let f = g.sites[i].owner;
    let mut s = Staff::new(f, false);
    let b = unit_battalion(&g.world.units.iter().filter(|u| u.faction == f).min_by_key(|u| hex_distance(u.pos, g.sites[i].at)).unwrap().id);
    let goal = g.sites[county(&g, "平阳县")].at;
    g.industry = [1e6; 2];
    assert_eq!(s.send(&mut g, &[b], goal), 1);
    for _ in 0..200 {
        s.command(&mut g);
        g.advance();
    }
    assert!(g.world.units.iter().any(|u| u.faction == f && unit_battalion(&u.id) == b && u.pos == goal));
    assert_eq!(g.raised, [0; 2]);
}
