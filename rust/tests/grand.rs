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

/// `f` 的一个嫡系步兵连（第 `k` 连），放在 `at`。开局没有嫡系，拿保安团的连改一个。
fn company(g: &Grand, f: Faction, k: usize, at: Axial) -> Unit {
    let u = g.world.units.iter().find(|u| u.faction == f).unwrap().clone();
    Unit { id: format!("f{:03}-{:04}-{k:02}", f.0, 1000 + f.0 as u16), pos: at, path: Vec::new(), ..u }
}

/// `f` 只留一个嫡系步兵连，放到 `at`。
fn lone(g: &mut Grand, f: Faction, at: Axial) {
    let u = company(g, f, 5, at);
    g.world.units.retain(|x| x.faction != f);
    g.world.units.push(u);
}

/// 军阀 `k` 添一个嫡系连在 `at`。
fn lone_at(g: &mut Grand, k: u16, at: Axial) {
    let fresh = game();
    g.world.units.push(company(&fresh, Faction(k), 5, at));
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
    assert_eq!((g.sites.len(), g.lords.len()), (80, 80));
    for (i, s) in g.sites.iter().enumerate() {
        assert_eq!(s.owner, Faction(i as u16));
        assert!(g.world.units.iter().filter(|u| u.faction == s.owner).all(is_militia), "{}开局不该有嫡系", s.name);
        assert!(s.men > 0.0 && s.ind > 0.0, "{}没有资源", s.name);
    }
    assert!((g.shares().iter().sum::<f64>() - 1.0).abs() < 1e-9);
    assert!(g.lords[town(&g, "温州市区")].name.starts_with("温州市守备长"));
    assert!(g.lords.iter().any(|l| l.name.starts_with("景宁县守备长")), "{:?}", g.lords.iter().map(|l| &l.name).collect::<Vec<_>>());
}

/// 插旗：占满 6 小时才易手，攒的人力清空；走了以后仍归他
#[test]
fn a_town_changes_hands_only_after_the_flag_is_up() {
    let mut g = game();
    let (i, foe) = (town(&g, "瑞安市"), Faction(town(&g, "平阳县") as u16));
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
    let guards = |g: &Grand| g.world.units.iter().filter(|u| unit_battalion(&u.id) == MILITIA + i as u16).count();
    pass(&mut g, 100);
    assert_eq!(guards(&g), 0, "人还没攒够一个连");
    // 一半人力先给保安团，征兵把另一半用光也不耽误
    for _ in 0..DAY as i32 * 5 {
        g.sites[i].pool = 0.0;
        pass(&mut g, 1);
    }
    let want = (g.sites[i].men * GUARD_SHARE * (5.0 + 100.0 / DAY) / 150.0) as usize;
    assert!(want >= 2 && (want - 1..=want).contains(&guards(&g)), "{} / {want}", guards(&g));
    // 满编以后不再分，留的人力还回去
    for k in 0..g.sites[i].militia() {
        let id = format!("f{i:03}-{}-{k:02}", MILITIA as usize + i);
        if g.world.units.iter().all(|u| u.id != id) {
            let mut u = company(&g, foe, 1, g.sites[i].zone[k]);
            u.id = id;
            g.world.units.push(u);
        }
    }
    (g.sites[i].pool, g.sites[i].guard_pool) = (0.0, 100.0);
    pass(&mut g, 40);
    assert!(!g.sites[i].short && g.sites[i].guard_pool == 0.0 && g.sites[i].pool > 100.0);
}

/// 大城市要整片清干净：一个连躲在郊区，就插不了旗；兵力悬殊时他藏不住
#[test]
fn one_company_in_the_suburbs_holds_the_city() {
    let mut g = game();
    let i = town(&g, "瑞安市");
    let (owner, foe) = (g.sites[i].owner, Faction(town(&g, "平阳县") as u16));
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

/// 保安团按人口定编：6 万以下 3 个连，100 万以上 12 个连，中间直线算
#[test]
fn militia_grows_with_population() {
    assert_eq!([2.0, 6.0, 20.0, 53.0, 90.0, 100.0, 300.0].map(militia_size), [3, 3, 4, 8, 11, 12, 12]);
    let g = game();
    let (big, small) = (town(&g, "瑞安市"), town(&g, "景宁畲族自治县"));
    assert!(g.sites[big].guess(0) == 12.0 && g.sites[small].guess(0) < 5.0);
}

/// 保安团：每县都有，人人在本县；调不动，跑散了会回岗位
#[test]
fn militia_stays_in_its_own_county() {
    let mut g = game();
    for (i, s) in g.sites.iter().enumerate() {
        let team: Vec<&Unit> = g.world.units.iter().filter(|u| unit_battalion(&u.id) == MILITIA + i as u16).collect();
        assert_eq!(team.len(), militia_size(s.men));
        assert!(team.iter().all(|u| u.faction == s.owner && s.zone.contains(&u.pos) && u.kind == UnitKind::Infantry && u.strength == tpl(u.kind).max_strength));
    }
    let i = town(&g, "瑞安市");
    let f = g.sites[i].owner;
    let at = g.sites[i].at;
    let mut s = Staff::new(f.0, false);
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
    let (i, foe) = (town(&g, "瑞安市"), Faction(town(&g, "平阳县") as u16));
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
        all.push(company(&g, Faction(k as u16), 5, p));
    }
    g.world.units = all;
    for k in 0..3u16 {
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
    let f = Faction(from as u16);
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
    let foe = Faction(to as u16);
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
    assert!(g.world.units.iter().all(is_militia) && g.sites[i].tax > 0.0 && g.lords[i].industry == 0.0);
}

/// 部署：扣附近自己各县的人力和全势力工业，部队出现在县城旁边，编进指定军团
#[test]
fn deploying_spends_nearby_men_and_industry() {
    let mut g = game();
    let (i, j, far) = (town(&g, "瑞安市"), town(&g, "平阳县"), town(&g, "开化县"));
    let f = Faction(i as u16);
    (g.sites[j].owner, g.sites[far].owner) = (f, f);
    g.world.units.retain(|u| u.faction == f);
    (g.sites[i].pool, g.sites[j].pool) = (COST_MEN - 300.0, 500.0);
    let corps = g.new_corps(f.0).unwrap();
    g.lords[i].industry = 0.0;
    assert!(g.deploy(f.0, i, Some(corps)).unwrap_err().contains("工业不够"));
    g.lords[i].industry = COST_IND + 1.0;
    let keep = g.sites[far].pool;
    let b = g.deploy(f.0, i, Some(corps)).unwrap();
    assert!(g.sites[i].pool == 0.0 && (g.sites[j].pool - 200.0).abs() < 1e-6, "近的先出");
    assert_eq!(g.sites[far].pool, keep, "几百里外的县不出人");
    assert!((g.lords[i].industry - 1.0).abs() < 1e-6);
    assert_eq!(g.bats[&b].corps, corps);
    let new: Vec<&Unit> = g.world.units.iter().filter(|u| unit_battalion(&u.id) == b).collect();
    assert_eq!(new.len(), BATTALION);
    assert!(new.iter().all(|u| hex_distance(u.pos, g.sites[i].at) < 20));
}

/// 别人的县、人力不够、城外有敌军，都不能部署
#[test]
fn deploying_is_refused_when_it_should_be() {
    let mut g = game();
    let i = town(&g, "瑞安市");
    let (f, foe) = (Faction(i as u16), Faction(town(&g, "平阳县") as u16));
    g.lords[i].industry = 1e6;
    g.lords[foe.0 as usize].industry = 1e6;
    g.sites[i].pool = g.sites[i].cap();
    assert!(g.deploy(foe.0, i, Some(0)).is_err());
    let at = g.sites[i].at.neighbors()[0];
    lone(&mut g, foe, at);
    assert!(g.deploy(f.0, i, Some(0)).unwrap_err().contains("敌军"));
    g.world.units.retain(|u| u.faction != foe);
    g.sites[i].pool = 0.0;
    assert!(g.deploy(f.0, i, Some(0)).unwrap_err().contains("人力不够"));
}

/// 参谋只替玩家行军，不替玩家部署；玩家派出去的营会到目标
#[test]
fn player_orders_move_a_battalion() {
    let mut g = game();
    let i = town(&g, "瑞安市");
    let f = Faction(i as u16);
    g.world.units.retain(|u| u.faction == f);
    g.lords[i].industry = COST_IND;
    g.sites[i].pool = COST_MEN;
    assert_eq!(g.deploy(f.0, i, Some(0)).unwrap(), 1);
    assert!(g.news.last().unwrap().2.contains("征兵") && g.news.last().unwrap().2.contains("1380 人力、1950 工业"), "战报要写清花了多少");
    let mut s = Staff::new(f.0, false);
    let goal = g.sites[town(&g, "平阳县")].at;
    assert_eq!(s.send(&mut g, &[1], goal), 1);
    for _ in 0..300 {
        s.command(&mut g);
        g.advance();
    }
    assert!(g.world.units.iter().any(|u| unit_battalion(&u.id) == 1 && u.pos == goal));
    assert_eq!(g.lords[i].raised, 1);
}

/// 推进到下一次零点结税之后
fn midnight(g: &mut Grand) {
    g.advance();
    while (g.world.tick * SECONDS_PER_TICK + BATTLE_START_HOUR * 3600) % 86_400 != 0 {
        g.advance();
    }
}

/// 攻占 → 税存在县里 → 改派 → 下次零点连存着的一起收；原主打回来则归原主
#[test]
fn tax_waits_in_the_county_until_someone_can_collect_it() {
    let mut g = game();
    let (i, j) = (town(&g, "瑞安市"), town(&g, "平阳县"));
    g.world.units.clear();
    let (me, old) = (j as u16, i as u16);
    g.lords.iter_mut().for_each(|l| l.industry = 0.0);
    g.sites[i].owner = Faction(me);
    midnight(&mut g);
    midnight(&mut g);
    let ind = g.sites[i].ind;
    assert_eq!((g.sites[i].lord, g.taxed(i), g.recruiter(i)), (old, None, me), "易手不换税籍，首领可以征兵");
    assert!(g.sites[i].tax > ind && g.lords[i].industry == 0.0, "税存在县里：{}", g.sites[i].tax);
    assert!((g.lords[j].got - g.sites[j].ind).abs() < 1e-6);
    // 只有首领能改派；空着的县随时能派，换掉现任一天只能一个
    assert!(g.reassign(old, i, me, FULL).is_err());
    g.reassign(me, i, me, FULL).unwrap();
    assert!(g.can_reassign(me), "空县派人不占当天的名额");
    let k = g.sites.len() - 1;
    (g.sites[k].owner, g.sites[k].lord) = (Faction(me), old);
    g.reassign(me, k, me, FULL).unwrap();
    g.sites[k].lord = k as u16;
    g.sites[k].owner = Faction(k as u16);
    let (held, had) = (g.sites[i].tax, g.lords[j].industry);
    midnight(&mut g);
    assert!(g.lords[j].industry > had + held + ind * 0.9, "存着的一次发完");
    assert!(g.can_reassign(me) && g.sites[i].tax < ind * 0.01);
    // 存税有上限
    g.sites[i].lord = old;
    g.sites[i].tax = ind * 99.0;
    midnight(&mut g);
    assert!(g.sites[i].tax <= ind * HOLD_DAYS + 1e-6);
}

/// 提拔：拨一个县一个营；税按县里的档位逐级上缴；只有直属上级能改法，十天一次
#[test]
fn taxes_climb_the_ladder_by_county_law() {
    let mut g = game();
    let (i, j, k) = (town(&g, "瑞安市"), town(&g, "平阳县"), town(&g, "苍南县"));
    let top = j as u16;
    g.world.units.clear();
    for x in [i, k] {
        (g.sites[x].owner, g.sites[x].lord) = (Faction(top), top);
    }
    (g.lords[j].industry, g.sites[j].pool) = (1e6, 1e6);
    let (a, b) = (g.deploy(top, j, Some(0)).unwrap(), g.deploy(top, j, Some(0)).unwrap());
    assert!(g.appoint(top, i, 777, None, LAW).is_err(), "要有自己的营");
    let mid = g.appoint(top, i, a, None, LAW).unwrap();
    assert!(mid >= 80 && g.lords[mid as usize].up == Some(top) && g.taxed(i) == Some(mid) && g.bats[&a].lord == mid);
    // 再下一层：把苍南和一个营给中间层，由他提拔
    (g.sites[k].lord, g.bats.get_mut(&b).unwrap().lord) = (mid, mid);
    let low = g.appoint(mid, k, b, None, LAW).unwrap();
    assert_eq!((g.head(low), g.holds(mid), g.subs(top)), (Faction(top), 1, 1));
    // 越级不行，自己也不行
    assert!(g.set_law(top, k, 50).is_err() && g.set_law(low, k, 10).is_err() && g.set_law(top, j, 50).is_err() && g.set_law(mid, k, 0).is_err() && g.set_law(mid, k, 101).is_err());
    // 派人时刚定过税率，10 天后才能加
    assert!(g.set_law(mid, k, 31).unwrap_err().contains("10 天"));
    g.sites[k].law_at = None;
    // 10 天只能加 2 个点；减税随时可以
    assert!(g.set_law(mid, k, 33).unwrap_err().contains("2 个点"));
    g.set_law(mid, k, 32).unwrap();
    assert!(g.set_law(mid, k, 33).unwrap_err().contains("10 天"));
    g.set_law(mid, k, 20).unwrap();
    g.sites[k].law = 50;
    g.sites.iter_mut().for_each(|s| s.tax = 0.0);
    g.sites[k].tax = 1000.0;
    for x in [top, mid, low] {
        g.lords[x as usize].industry = 0.0;
    }
    midnight(&mut g);
    let inc = |x: usize| g.sites[x].ind;
    let day = (g.lords[low as usize].industry * 2.0 - 1000.0) / inc(k);
    assert!(day > 0.0 && day <= 1.01);
    let full = 1000.0 + day * inc(k);
    assert!((g.lords[low as usize].industry - full * 0.5).abs() < 1e-6);
    assert!((g.lords[mid as usize].industry - (full * 0.25 + day * inc(i) * 0.7)).abs() < 1e-6);
    assert!((g.lords[j].industry - (full * 0.25 + day * inc(i) * 0.3 + day * inc(j))).abs() < 1e-6);
    // 在下属的县里，征兵的是下属
    assert!(g.deploy(top, k, Some(0)).unwrap_err().contains("征兵"));
}

/// 直接收税的县：开局最多 4 个，每过 60 天多 1 个
#[test]
fn direct_counties_grow_every_sixty_days() {
    let days = |d: i32| most_sites(d * DAY as i32);
    assert_eq!([days(0), days(59), days(60), days(119), days(120), days(365)], [4, 4, 5, 5, 6, 10]);
    let mut g = game();
    let top = town(&g, "平阳县") as u16;
    let more: Vec<usize> = (0..80).filter(|&x| x != top as usize).take(4).collect();
    more.iter().for_each(|&x| g.sites[x].owner = Faction(top));
    more[1..].iter().for_each(|&x| g.sites[x].lord = top);
    assert!(g.reassign(top, more[0], top, FULL).is_err());
    g.world.tick = 60 * DAY as i32;
    g.reassign(top, more[0], top, FULL).unwrap();
    assert_eq!(g.holds(top), 5);
}

/// 各级上限：县、下属、团、营
#[test]
fn every_level_has_a_cap() {
    let mut g = game();
    let j = town(&g, "平阳县");
    let top = j as u16;
    g.world.units.clear();
    let more: Vec<usize> = (0..80).filter(|&x| x != j).take(MAX_SITES).collect();
    for &x in &more {
        g.sites[x].owner = Faction(top);
    }
    for &x in &more[1..] {
        g.sites[x].lord = top;
    }
    assert!(g.reassign(top, more[0], top, FULL).unwrap_err().contains("4 个县"));
    (g.lords[j].industry, g.sites[j].pool) = (1e9, 1e9);
    for n in 0..BASE_BATS {
        let c = (n / CORPS_SIZE) as u16;
        assert_eq!(g.corps_load(top, c), n % CORPS_SIZE);
        let to = if n % CORPS_SIZE == 0 && c > 0 { None } else { Some(c) };
        g.deploy(top, j, to).unwrap();
        if n + 1 == CORPS_SIZE {
            assert!(g.deploy(top, j, Some(0)).unwrap_err().contains("满了"));
        }
    }
    assert!(g.deploy(top, j, None).unwrap_err().contains("下属"));
    assert!(g.new_corps(top).is_err());
    let bats: Vec<u16> = g.bats.keys().copied().collect();
    for n in 0..MAX_SUBS {
        let x = (0..80).find(|&x| g.taxed(x) == Some(top)).unwrap();
        g.appoint(top, x, bats[n], None, LAW).unwrap();
    }
    g.sites[more[0]].lord = top;
    assert!(g.appoint(top, more[0], bats[9], None, LAW).unwrap_err().contains("4 个"));
}

/// 没兵没县就下野；打垮他的那家请不动他，别家可以；首领垮了，下属各自独立，同格的分开
#[test]
fn beaten_lords_leave_office_and_their_men_split_up() {
    let mut g = game();
    let (i, j, far) = (town(&g, "瑞安市"), town(&g, "平阳县"), town(&g, "开化县"));
    let (old, foe, other) = (i as u16, j as u16, far as u16);
    g.world.units.clear();
    let at = g.sites[i].at;
    lone_at(&mut g, foe, at);
    pass(&mut g, FLAG_TICKS);
    assert!(g.sites[i].owner == Faction(foe) && g.lords[i].out && g.lords[i].beaten == Some(foe));
    assert!(g.news.iter().any(|n| n.1 == old && n.2.contains("下野")));
    for k in [foe, other] {
        (g.lords[k as usize].industry, g.sites[k as usize].pool) = (1e6, 1e6);
    }
    let b = g.deploy(foe, j, Some(0)).unwrap();
    assert!(g.appoint(foe, j, b, Some(old), LAW).unwrap_err().contains("不肯"));
    assert!(g.appoint(foe, j, b, Some(other), LAW).unwrap_err().contains("没有在野"));
    let b = g.deploy(other, far, Some(0)).unwrap();
    assert_eq!(g.appoint(other, far, b, Some(old), LAW).unwrap(), old);
    assert!(!g.lords[i].out && g.head(old) == Faction(other));

    // 首领丢光了地和兵，两个下属的兵叠在一格：各自独立、分到两格
    let mut g = game();
    g.world.units.clear();
    for k in [old, foe] {
        g.lords[k as usize].up = Some(other);
        lone_at(&mut g, k, at);
        g.world.units.last_mut().unwrap().faction = Faction(other);
    }
    for s in &mut g.sites {
        s.owner = Faction(0);
    }
    pass(&mut g, 1);
    assert!(g.lords[far].out && g.head(old) == Faction(old) && g.head(foe) == Faction(foe));
    let u = &g.world.units;
    assert!(u[0].faction == Faction(old) && u[1].faction == Faction(foe) && u[0].pos != u[1].pos);
}

/// 一局 AI 打下来，层级自己长出来，各级都不超限
#[test]
fn ai_lords_build_a_ladder_within_the_caps() {
    let mut g = game();
    g.world.units.clear();
    let j = town(&g, "杭州市区");
    for s in &mut g.sites[..30] {
        s.owner = Faction(j as u16);
    }
    let mut staff = Vec::new();
    for _ in 0..DAY as i32 * 24 {
        enlist(&mut staff, &mut g);
        let all = staff.iter_mut().filter(|s| g.head(s.me) == Faction(j as u16));
        for s in all.collect::<Vec<_>>() {
            s.command(&mut g);
        }
        g.advance();
        // 只看内政，不判输赢
        g.world.winner = None;
    }
    let me = Faction(j as u16);
    let live: Vec<u16> = (0..g.lords.len() as u16).filter(|&k| !g.lords[k as usize].out).collect();
    for &k in &live {
        assert!(g.holds(k) <= most_sites(g.world.tick) && g.subs(k) <= most_subs(usize::MAX) && g.battalions(k) <= g.quota(k));
    }
    let (own, taxed) = ((0..80).filter(|&i| g.sites[i].owner == me).count(), (0..80).filter(|&i| g.sites[i].owner == me && g.taxed(i).is_some()).count());
    assert!(own >= 30 && taxed >= 14, "{own} 县收税 {taxed}");
    assert!(live.iter().any(|&k| g.lords[k as usize].up.is_some_and(|u| g.lords[u as usize].up.is_some())), "该有三层");
}

/// 嫡系补充：在自己县里先补残连、再重建打光的连，按缺多少算钱；敌人在旁边、在别人县里、关了开关都不补
#[test]
fn own_troops_are_refilled_behind_the_lines() {
    let mut g = game();
    let (i, j) = (town(&g, "瑞安市"), town(&g, "平阳县"));
    let (me, foe) = (i as u16, Faction(j as u16));
    g.world.units.clear();
    (g.lords[i].industry, g.sites[i].pool) = (1e5, g.sites[i].cap());
    let b = g.deploy(me, i, Some(0)).unwrap();
    let six = REFILL_HOURS * 3600 / SECONDS_PER_TICK;
    let full = tpl(UnitKind::Infantry).max_strength;
    // 打残一个步兵连，打光一个步兵连和炮兵连
    g.world.units.retain(|u| !matches!(unit_company(&u.id), 0 | 4));
    g.world.units[0].strength = full * 0.4;
    g.world.rebuild_occupancy();
    let alone = |g: &mut Grand| g.world.units.retain(|u| !is_militia(u));
    let ready = |g: &Grand| g.world.units.iter().filter(|u| unit_battalion(&u.id) == b && u.strength == tpl(u.kind).max_strength).count();
    let (bank, spot) = (g.lords[i].industry, g.sites[i].at);
    // 敌人在旁边
    lone_at(&mut g, foe.0, Axial { q: spot.q + 7, r: spot.r });
    g.lords[i].no_refill = true;
    pass(&mut g, six);
    assert_eq!(ready(&g), 7);
    g.world.units.retain(|u| u.faction != foe);
    g.sites.iter_mut().for_each(|s| s.tax = 0.0);
    g.lords[i].no_refill = false;
    g.sites[i].owner = foe;
    pass(&mut g, six);
    alone(&mut g);
    assert_eq!(ready(&g), 7, "别人的县里补不了");
    g.sites[i].owner = Faction(me);
    (g.sites[i].flag, g.sites[i].pool) = (None, g.sites[i].cap());
    pass(&mut g, six);
    alone(&mut g);
    assert_eq!(ready(&g), 8);
    let paid = bank - g.lords[i].industry + g.lords[i].got - g.lords[i].fed;
    assert!((paid - 150.0 * 0.6).abs() < 1.0, "缺六成付六成：{paid}");
    pass(&mut g, six * 2);
    assert_eq!(ready(&g), BATTALION);
    assert!(g.world.units.iter().any(|u| unit_battalion(&u.id) == b && u.kind == UnitKind::Artillery));
    assert!((g.lords[i].refilled[0] - (90.0 + 30.0 + 150.0) * WOUNDED).abs() < 1.0 && (g.lords[i].refilled[1] - (90.0 + 600.0 + 150.0)).abs() < 1.0, "{:?}", g.lords[i].refilled);
}

/// 补给照引擎的规则消耗，由军阀花工业补，1 点换 1 点；离自己的县太远、金库空了都补不上；保安团不花钱
#[test]
fn supply_costs_industry() {
    let mut g = game();
    let (i, far) = (town(&g, "瑞安市"), town(&g, "开化县"));
    let me = i as u16;
    g.world.units.retain(is_militia);
    (g.lords[i].industry, g.sites[i].pool) = (1e5, g.sites[i].cap());
    let b = g.deploy(me, i, Some(0)).unwrap();
    let food = |g: &Grand| g.world.units.iter().filter(|u| unit_battalion(&u.id) == b).map(|u| u.supply).sum::<f64>();
    let full = food(&g);
    assert_eq!(full, 9.0 * 100.0 + 500.0);
    g.sites.iter_mut().for_each(|s| (s.ind, s.tax) = (0.0, 0.0));
    let bank = g.lords[i].industry;
    pass(&mut g, 160);
    // 十小时静止：十个连各用 1 点
    assert!((bank - g.lords[i].industry - 10.0).abs() < 1.1 && full - food(&g) < 1.1, "花了 {}", bank - g.lords[i].industry);
    assert!((g.lords[i].fed - (bank - g.lords[i].industry)).abs() < 1e-6);
    g.lords[i].industry = 0.0;
    pass(&mut g, 80);
    assert!(full - food(&g) > 4.5 && g.lords[i].industry == 0.0, "没钱就补不上");
    // 远在天边：有钱也送不到
    g.lords[i].industry = 1e5;
    let to = g.sites[far].at;
    g.world.units.retain(|u| unit_battalion(&u.id) == b);
    g.world.units.iter_mut().for_each(|u| u.pos = to);
    let had = food(&g);
    pass(&mut g, 32);
    assert!(food(&g) < had && g.lords[i].industry == 1e5);
}

/// 官职跟着手下的营数升（下属的也算），打输了不降，下野清零
#[test]
fn titles_follow_the_battalions_he_has_led() {
    let mut g = game();
    let (i, j) = (town(&g, "瑞安市"), town(&g, "平阳县"));
    let me = i as u16;
    let who = g.lords[i].person.clone();
    assert_eq!(g.lords[i].name, format!("瑞安市守备长{who}"));
    (g.lords[i].corps, g.lords[i].industry) = (vec!["第1团".into(), "第2团".into()], 1e6);
    let mut raise = |g: &mut Grand, n: usize| {
        for k in 0..n {
            g.sites[i].pool = 1e6;
            let c = (g.battalions(me) / CORPS_SIZE) as u16;
            g.deploy(me, i, Some(c)).unwrap_or_else(|e| panic!("{k} {e}"));
        }
        g.advance();
    };
    raise(&mut g, 1);
    assert_eq!(g.lords[i].name, format!("瑞安团长{who}"));
    raise(&mut g, 4);
    assert_eq!(g.lords[i].name, format!("瑞安旅长{who}"));
    // 平阳归了他：拨一个营过去，上级的官职仍算上下属的营
    (g.sites[j].owner, g.sites[j].lord) = (Faction(me), me);
    let b = *g.bats.keys().next().unwrap();
    let sub = g.appoint(me, j, b, None, LAW).unwrap() as usize;
    assert!(g.lords[sub].name.starts_with("平阳团长") && g.lords[i].name.contains("旅长"));
    // 兵力分三笔：直辖 4 营、下属 1 营、两个县的保安团；下属那边只算他自己的
    let f = g.forces();
    let guards = [i, j].map(|k| militia_size(g.sites[k].men) as u32);
    assert_eq!(f[i].map(|x| x.0), [40, 10, guards[0] + guards[1]]);
    assert_eq!(f[sub].map(|x| x.0), [10, 0, guards[1]]);
    assert!((f[i][0].1 - 4.0 * COST_MEN).abs() < 1.0 && (f[i][2].1 - (guards[0] + guards[1]) as f64 * 150.0).abs() < 1.0);
    g.world.units.retain(is_militia);
    g.advance();
    assert_eq!(g.lords[i].name, format!("瑞安旅长{who}"), "打输了不降");
}

/// 炮营：4 个炮兵连，省人力、费工业；打光的炮兵连还补成炮兵
#[test]
fn a_battery_trades_industry_for_men() {
    let mut g = game();
    let i = town(&g, "瑞安市");
    g.world.units.retain(|u| is_militia(u) && u.faction == Faction(i as u16));
    let [men, ind] = price(BATTERY);
    assert_eq!((price(1), [men, ind]), ([COST_MEN, COST_IND], [1020.0, 3300.0]));
    (g.lords[i].industry, g.sites[i].pool) = (ind, g.sites[i].cap());
    let pool = g.sites[i].pool;
    let b = g.deploy_with(i as u16, i, Some(0), BATTERY).unwrap();
    assert!((pool - g.sites[i].pool - men).abs() < 1e-6 && g.lords[i].industry.abs() < 1e-6);
    let guns = |g: &Grand| g.world.units.iter().filter(|u| unit_battalion(&u.id) == b && u.kind == UnitKind::Artillery).count();
    assert_eq!(guns(&g), BATTERY);
    g.world.units.retain(|u| unit_battalion(&u.id) != b || unit_company(&u.id) != 2);
    g.world.rebuild_occupancy();
    (g.lords[i].industry, g.sites[i].pool) = (1e5, g.sites[i].cap());
    pass(&mut g, REFILL_HOURS * 3600 / SECONDS_PER_TICK);
    assert_eq!(guns(&g), BATTERY);
}

/// 保安团的残连补人：一半伤兵归队，只花一半人力
#[test]
fn half_of_the_militia_losses_come_back() {
    let mut g = game();
    let i = town(&g, "瑞安市");
    g.world.units.retain(|u| is_militia(u) && u.faction == Faction(i as u16));
    g.world.units[0].strength /= 2.0;
    g.sites[i].guard_pool = 1e4;
    pass(&mut g, MILITIA_HOURS * 3600 / SECONDS_PER_TICK);
    assert!(g.world.units.iter().all(|u| u.strength == tpl(u.kind).max_strength));
    assert!((g.lords[i].guard_men - 150.0 * 0.5 * WOUNDED).abs() < 1e-6, "{}", g.lords[i].guard_men);
}

/// 三省图：244 个县全在，浙江那 80 个县的城区、人口和单独的浙江图一格不差
#[test]
fn zhejiang_sits_unchanged_in_three_provinces() {
    let (a, b) = (Nation::load_war("data/zhejiang.map").unwrap(), Nation::load_war("data/three.map").unwrap());
    assert_eq!((a.towns.len(), b.towns.len()), (80, 244));
    let col = |p: Axial| (p.q + (p.r - (p.r & 1)) / 2, p.r);
    let (p, q) = (col(a.towns[0][0]), col(b.towns[0][0]));
    let (dc, dr) = (q.0 - p.0, q.1 - p.1);
    assert_eq!(dr % 2, 0);
    for i in 0..80 {
        assert_eq!((&a.extra.counties[i].0, a.extra.counties[i].3), (&b.extra.counties[i].0, b.extra.counties[i].3));
    }
    let (mut same, la, lb) = (0, a.lands(), b.lands());
    for r in 0..a.terrain.rows {
        for c in 0..a.terrain.cols {
            let (x, y) = (offset_to_axial(c, r), offset_to_axial(c + dc, r + dr));
            let g = a.terrain.ground(x);
            if g != 8 {
                assert_eq!((g, a.terrain.height(x)), (b.terrain.ground(y), b.terrain.height(y)), "{c} {r}");
                let at = |t: &std::sync::Arc<project571_rs::terrain::Terrain>, c: i32, r: i32| (r * t.cols + c) as usize;
                assert_eq!(la[at(&a.terrain, c, r)], lb[at(&b.terrain, c + dc, r + dr)]);
                same += 1;
            }
        }
    }
    assert!(same > 600_000, "{same}");
}

/// 势力和部队的编号都能过千（全国两千多个县）
#[test]
fn ids_go_past_three_digits() {
    for k in [7, 300, 2519] {
        let id = format!("f{k:03}-{}-04", MILITIA + k);
        assert_eq!((unit_battalion(&id), unit_company(&id)), (MILITIA + k, 4));
        let f: Faction = serde_json::from_str(&serde_json::to_string(&Faction(k)).unwrap()).unwrap();
        assert_eq!(f, Faction(k));
    }
}

/// 手下每有一个 100% 上缴的县，嫡系上限多一个营，中间层也一样；自己收的、没交满的不算
#[test]
fn paid_up_counties_raise_the_battalion_cap() {
    let mut g = game();
    let j = town(&g, "平阳县");
    let top = j as u16;
    g.world.units.clear();
    let more: Vec<usize> = (0..80).filter(|&x| x != j).take(3).collect();
    for &x in &more {
        g.sites[x].owner = Faction(top);
        g.lords[x].up = Some(top);
        g.sites[x].law = FULL;
    }
    g.sites[j].law = FULL;
    assert_eq!((g.quota(top), g.quota(more[0] as u16)), (BASE_BATS + 3, BASE_BATS));
    // 中间层：手下的手下也算，上级的上限不变
    g.lords[more[2]].up = Some(more[1] as u16);
    g.lords[more[1]].up = Some(more[0] as u16);
    assert_eq!([top, more[0] as u16, more[1] as u16, more[2] as u16].map(|k| g.quota(k)), [3, 2, 1, 0].map(|n| BASE_BATS + n));
    (g.lords[j].industry, g.sites[j].pool) = (1e9, 1e9);
    for n in 0..BASE_BATS + 3 {
        let c = (0..g.lords[j].corps.len() as u16).find(|&c| g.corps_load(top, c) < CORPS_SIZE);
        g.deploy(top, j, c).unwrap_or_else(|e| panic!("第 {n} 个营：{e}"));
    }
    assert_eq!(g.lords[j].corps.len(), 5);
    assert!(g.deploy(top, j, Some(4)).unwrap_err().contains("19 个营"));
    // 减了税：上限跟着降，已有的营留着
    g.sites[more[0]].law = FULL - 1;
    assert_eq!((g.quota(top), g.battalions(top)), (BASE_BATS + 2, BASE_BATS + 3));
    g.sites[more[0]].law = FULL;
    // 再多也只有 128 个
    for x in 0..g.sites.len() {
        g.sites[x].owner = Faction(top);
        g.sites[x].law = FULL;
        g.lords[x].up = (x != j).then_some(top);
    }
    assert_eq!(g.quota(top), (BASE_BATS + g.sites.len() - 1).min(MOST_BATS));
}

/// 空着的县一天能派好几个；换掉现任收税人一天只能换一个。
#[test]
fn vacant_counties_are_filled_at_once_but_sitting_collectors_change_one_a_day() {
    let mut g = game();
    let (me, sub) = (town(&g, "平阳县") as u16, town(&g, "瑞安市") as u16);
    let took: Vec<usize> = (0..g.sites.len()).filter(|&i| i != me as usize && i != sub as usize).take(4).collect();
    g.lords[sub as usize].up = Some(me);
    g.sites[sub as usize].owner = Faction(me);
    took.iter().for_each(|&i| g.sites[i].owner = Faction(me));
    for &i in &took[..3] {
        g.reassign(me, i, me, FULL).unwrap();
    }
    g.reassign(me, took[3], sub, FULL).unwrap();
    assert!(g.can_reassign(me));
    g.reassign(me, took[0], sub, FULL).unwrap();
    assert!(!g.can_reassign(me));
    assert!(g.reassign(me, took[1], sub, FULL).unwrap_err().contains("今天"));
}
