//! 大地图战争：一个县一个势力、插旗、装船、人力上限、手动部署。用浙江地图（在 git 里）。
use project571_rs::campaign::WATER;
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

/// `f` 的一个嫡系步兵连（第 1 营第 `k` 连），放在 `at`。开局没有嫡系，拿保安团的连改一个。
fn company(g: &Grand, f: Faction, k: usize, at: Axial) -> Unit {
    let u = g.world.units.iter().find(|u| u.faction == f).unwrap().clone();
    Unit { id: format!("f{:03}-0001-{k:02}", f.0), pos: at, path: Vec::new(), ..u }
}

/// `f` 只留一个嫡系步兵连，放到 `at`。
fn lone(g: &mut Grand, f: Faction, at: Axial) {
    let u = company(g, f, 5, at);
    g.world.units.retain(|x| x.faction != f);
    g.world.units.push(u);
}

fn pass(g: &mut Grand, ticks: i32) {
    for _ in 0..ticks {
        g.advance();
    }
}

/// 开局 80 个县各是一家，只有保安团、没有嫡系；资源加起来正好是全省
#[test]
fn every_county_starts_as_its_own_power() {
    let g = game();
    assert_eq!((g.sites.len(), g.powers.len()), (80, 80));
    for (i, s) in g.sites.iter().enumerate() {
        assert_eq!(s.owner, Faction(i as u8));
        assert!(g.world.units.iter().filter(|u| u.faction == s.owner).all(is_militia), "{}开局不该有嫡系", s.name);
        assert!(s.men > 0.0 && s.ind > 0.0, "{}没有资源", s.name);
    }
    assert!((g.shares().iter().sum::<f64>() - 1.0).abs() < 1e-9);
    assert_eq!(g.powers[town(&g, "温州市区")].name, "温州");
}

/// 插旗：占满 6 小时才易手，攒的人力清空；走了以后仍归他
#[test]
fn a_town_changes_hands_only_after_the_flag_is_up() {
    let mut g = game();
    let (i, foe) = (town(&g, "瑞安市"), Faction(town(&g, "平阳县") as u8));
    let (owner, at) = (g.sites[i].owner, g.sites[i].at);
    lone(&mut g, foe, at);
    // 保安团还在：插不了旗
    g.world.units.retain(|u| u.faction == foe || u.faction == owner && is_militia(u));
    assert!(g.world.units.len() > 2);
    pass(&mut g, 1);
    assert!(g.sites[i].contested && g.sites[i].flag.is_none());
    let mut g = game();
    lone(&mut g, foe, at);
    g.world.units.retain(|u| u.faction == foe);
    pass(&mut g, FLAG_TICKS - 1);
    assert_eq!((g.sites[i].owner, g.sites[i].flag), (owner, Some((foe, FLAG_TICKS - 1))));
    pass(&mut g, 1);
    assert_eq!((g.sites[i].owner, g.sites[i].flag), (foe, None));
    assert!(g.sites[i].pool < g.sites[i].men);
    g.world.units.clear();
    pass(&mut g, 3);
    assert_eq!(g.sites[i].owner, foe);
    // 新主人的保安团从零慢慢重建
    let guards = |g: &Grand| g.world.units.iter().filter(|u| is_militia(u) && u.faction == foe).count();
    pass(&mut g, 100);
    assert_eq!(guards(&g), 0, "人力攒过一半才补");
    g.sites[i].pool = g.sites[i].cap();
    pass(&mut g, 200);
    assert!((2..4).contains(&guards(&g)), "{}", guards(&g));
}

/// 大城市要整片清干净：一个连躲在郊区，就插不了旗；兵力悬殊时他藏不住
#[test]
fn one_company_in_the_suburbs_holds_the_city() {
    let mut g = game();
    let i = town(&g, "瑞安市");
    let (owner, foe) = (g.sites[i].owner, Faction(town(&g, "平阳县") as u8));
    let (at, far) = (g.sites[i].at, *g.sites[i].zone.last().unwrap());
    assert!(g.sites[i].cells.len() > 300 && hex_distance(at, far) > 30, "瑞安城区是真实大小");
    lone(&mut g, owner, far);
    let post: Vec<Axial> = g.sites[i].zone[..6].to_vec();
    lone(&mut g, foe, post[0]);
    g.world.units.retain(|u| u.faction == foe || u.faction == owner);
    pass(&mut g, 2);
    assert!(g.sites[i].contested && g.sites[i].flag.is_none() && g.revealed.is_empty());
    for (k, &p) in post.iter().enumerate().skip(1) {
        let u = company(&g, foe, 10 + k, p);
        g.world.units.push(u);
    }
    pass(&mut g, 1);
    assert!(g.revealed.iter().any(|r| r.0 == foe), "6 比 1，残敌该露出来");
    g.world.units.retain(|u| u.faction == foe);
    pass(&mut g, 1);
    assert_eq!(g.sites[i].flag, Some((foe, 1)));
}

/// 保安团：每县都有，人人在本县；调不动，跑散了会回岗位
#[test]
fn militia_stays_in_its_own_county() {
    let mut g = game();
    for (i, s) in g.sites.iter().enumerate() {
        let team: Vec<&Unit> = g.world.units.iter().filter(|u| unit_battalion(&u.id) == MILITIA + i as u16).collect();
        assert_eq!(team.len(), MILITIA_SIZE);
        assert!(team.iter().all(|u| u.faction == s.owner && s.zone.contains(&u.pos) && u.kind == UnitKind::Infantry && u.strength == tpl(u.kind).max_strength));
    }
    let i = town(&g, "瑞安市");
    let f = g.sites[i].owner;
    let at = g.sites[i].at;
    let mut s = Staff::new(f, false);
    assert_eq!(s.send(&mut g, &[MILITIA + i as u16], at), 0, "保安团不听调");
    g.world.units.retain(|u| u.faction == f && is_militia(u));
    let (home, away) = (g.world.units[0].pos, *g.sites[i].zone.last().unwrap());
    g.world.units[0].pos = away;
    pass(&mut g, 600);
    assert_eq!(g.world.units[0].pos, home);
    // 跑出县界的就散了
    let other = g.sites[town(&g, "平阳县")].at;
    let id = g.world.units[0].id.clone();
    g.world.units[0].pos = other;
    pass(&mut g, 1);
    assert!(g.world.units.iter().all(|u| u.id != id));
}

/// 中途走开，旗一点点落回去
#[test]
fn the_flag_comes_down_when_the_attacker_leaves() {
    let mut g = game();
    let (i, foe) = (town(&g, "瑞安市"), Faction(town(&g, "平阳县") as u8));
    let at = g.sites[i].at;
    lone(&mut g, foe, at);
    g.world.units.retain(|u| u.faction == foe);
    pass(&mut g, 10);
    g.world.units.clear();
    pass(&mut g, 4);
    assert_eq!(g.sites[i].flag, Some((foe, 6)));
    pass(&mut g, 6);
    assert_eq!(g.sites[i].flag, None);
}

/// 三家挨在一起：两两都是敌人
#[test]
fn three_powers_fight_each_other() {
    let mut g = game();
    let c = g.sites[town(&g, "瑞安市")].at;
    let near = [c, c.neighbors()[0], c.neighbors()[1]];
    let mut all = Vec::new();
    for (k, p) in near.into_iter().enumerate() {
        all.push(company(&g, Faction(k as u8), 5, p));
    }
    g.world.units = all;
    for k in 0..3u8 {
        let to = near[(k as usize + 1) % 3];
        let id = g.world.units[k as usize].id.clone();
        g.world.apply_orders(Faction(k), &[Order { unit: id, path: Some(vec![to]), ..Default::default() }]);
    }
    g.advance();
    assert!(g.world.units.iter().all(|u| u.strength < tpl(u.kind).max_strength), "三家都该挨打");
}

/// 海岛打得到：普陀的兵自己装船、过海、上岸；在水上只挨打不还手
#[test]
fn troops_cross_the_sea_by_boat() {
    let mut g = game();
    let (from, to) = (town(&g, "普陀区"), town(&g, "岱山县"));
    let f = Faction(from as u8);
    let (a, b) = (g.sites[from].at, g.sites[to].at);
    lone(&mut g, f, a);
    g.world.units.retain(|u| u.faction == f);
    // 只看渡海：各县没有人力，保安团补不出来
    for s in &mut g.sites {
        (s.pool, s.men) = (0.0, 0.0);
    }
    let path = g.world.find_route(a, f, b);
    let wet = path.iter().filter(|&&p| g.world.terrain.ground(p) == WATER).count();
    assert!(wet > 5, "该走水路，水上 {wet} 格");
    let id = g.world.units[0].id.clone();
    g.world.apply_orders(f, &[Order { unit: id, move_to: Some(b), ..Default::default() }]);
    let mut sea = None;
    for _ in 0..3000 {
        g.advance();
        let p = g.world.units[0].pos;
        if g.world.terrain.ground(p) == WATER {
            sea = Some(p);
        }
        if p == b {
            break;
        }
    }
    assert!(sea.is_some() && g.world.units[0].pos == b, "没有渡过去");

    // 船上的连和岸上的敌人只隔两格：岸上打得到船，船上不开火
    let mut g = game();
    let shore = path.iter().position(|&p| g.world.terrain.ground(p) == WATER).unwrap();
    let (land, water) = (path[shore - 1], path[shore + 1]);
    lone(&mut g, f, water);
    let foe = Faction(to as u8);
    lone(&mut g, foe, land);
    g.world.units.retain(|u| u.faction == f || u.faction == foe);
    pass(&mut g, 3);
    let hp = |f: Faction| g.world.units.iter().find(|u| u.faction == f).unwrap().strength;
    assert!(hp(f) < tpl(UnitKind::Infantry).max_strength && hp(foe) == tpl(UnitKind::Infantry).max_strength, "船 {} 岸 {}", hp(f), hp(foe));
}

/// 没人下令就不会冒出新部队；人力攒到上限就停
#[test]
fn men_pile_up_to_the_cap_and_nothing_deploys_by_itself() {
    let mut g = game();
    g.world.units.retain(is_militia);
    let i = town(&g, "瑞安市");
    g.sites[i].pool = g.sites[i].cap() - g.sites[i].men / DAY * 1.5;
    pass(&mut g, 4);
    assert_eq!(g.sites[i].pool, g.sites[i].cap());
    assert!(g.world.units.iter().all(is_militia) && g.powers[i].industry > 0.0);
}

/// 部署：扣附近自己各县的人力和全势力工业，部队出现在县城旁边，编进指定军团
#[test]
fn deploying_spends_nearby_men_and_industry() {
    let mut g = game();
    let (i, j, far) = (town(&g, "瑞安市"), town(&g, "平阳县"), town(&g, "开化县"));
    let f = Faction(i as u8);
    (g.sites[j].owner, g.sites[far].owner) = (f, f);
    g.world.units.retain(|u| u.faction == f);
    (g.sites[i].pool, g.sites[j].pool) = (400.0, 500.0);
    let corps = g.new_corps(f);
    assert!(g.deploy(f, i, Some(corps)).unwrap_err().contains("工业不够"));
    g.powers[i].industry = COST_IND + 1.0;
    let keep = g.sites[far].pool;
    let b = g.deploy(f, i, Some(corps)).unwrap();
    assert!(g.sites[i].pool == 0.0 && (g.sites[j].pool - 200.0).abs() < 1e-6, "近的先出");
    assert_eq!(g.sites[far].pool, keep, "几百里外的县不出人");
    assert!((g.powers[i].industry - 1.0).abs() < 1e-6);
    assert_eq!(g.powers[i].corps_of[&b], corps);
    let new: Vec<&Unit> = g.world.units.iter().filter(|u| unit_battalion(&u.id) == b).collect();
    assert_eq!(new.len(), BATTALION);
    assert!(new.iter().all(|u| hex_distance(u.pos, g.sites[i].at) < 20));
}

/// 别人的县、人力不够、城外有敌军，都不能部署
#[test]
fn deploying_is_refused_when_it_should_be() {
    let mut g = game();
    let i = town(&g, "瑞安市");
    let (f, foe) = (Faction(i as u8), Faction(town(&g, "平阳县") as u8));
    g.powers[i].industry = 1e6;
    g.powers[foe.0 as usize].industry = 1e6;
    g.sites[i].pool = g.sites[i].cap();
    assert!(g.deploy(foe, i, Some(0)).is_err());
    let at = g.sites[i].at.neighbors()[0];
    lone(&mut g, foe, at);
    assert!(g.deploy(f, i, Some(0)).unwrap_err().contains("敌军"));
    g.world.units.retain(|u| u.faction != foe);
    g.sites[i].pool = 0.0;
    assert!(g.deploy(f, i, Some(0)).unwrap_err().contains("人力不够"));
}

/// 参谋只替玩家行军，不替玩家部署；玩家派出去的营会到目标
#[test]
fn player_orders_move_a_battalion() {
    let mut g = game();
    let i = town(&g, "瑞安市");
    let f = Faction(i as u8);
    g.world.units.retain(|u| u.faction == f);
    g.powers[i].industry = COST_IND;
    g.sites[i].pool = COST_MEN;
    assert_eq!(g.deploy(f, i, Some(0)).unwrap(), 1);
    assert!(g.news.last().unwrap().2.contains("征兵") && g.news.last().unwrap().2.contains("700 人力"), "战报要写清花了多少");
    let mut s = Staff::new(f, false);
    let goal = g.sites[town(&g, "平阳县")].at;
    assert_eq!(s.send(&mut g, &[1], goal), 1);
    for _ in 0..300 {
        s.command(&mut g);
        g.advance();
    }
    assert!(g.world.units.iter().any(|u| unit_battalion(&u.id) == 1 && u.pos == goal));
    assert_eq!(g.powers[i].raised, 1);
}
