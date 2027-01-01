//! 勾选地区拼图。地区文件是生成的、不进 git，没有就跳过。
use project571_rs::campaign::OUTSIDE;
use project571_rs::engine::Faction;
use project571_rs::grand::Grand;
use project571_rs::nation::Nation;
use project571_rs::region::{catalogue, choose, compose, spec};

#[test]
fn a_bad_choice_is_refused() {
    assert!(choose("没有这个省").is_err());
    assert!(compose(&[]).is_err());
}

/// 全国（不含可选的几块）装得下，勾上全部也不超过上限。
#[test]
fn the_whole_country_fits() {
    let all = catalogue();
    assert!(all.iter().map(|r| r.counties).sum::<usize>() * 8 / 5 <= Faction::MOST + 1000);
    if !all.is_empty() {
        let v = choose("全国").unwrap();
        assert!(v.len() == 33 && v.iter().all(|r| r.group != "可选"), "{} 块", v.len());
    }
}

/// 拼出来的浙江，每一格、每个县都和单独的浙江图一样。
#[test]
fn zhejiang_is_the_same_when_joined() {
    let Ok(v) = choose("浙江+江西+福建") else { return eprintln!("没有地区文件，跳过") };
    let big = compose(&v).unwrap();
    assert_eq!(big.spec, spec(&v));
    let old = compose(&choose("浙江").unwrap()).unwrap();
    let (dc, dr) = (old.corner.0 - big.corner.0, old.corner.1 - big.corner.1);
    assert_eq!(dr & 1, 0, "行错开奇数，格子就歪了");
    let own = big.lands();
    let first = big.extra.counties.iter().position(|c| c.0 == old.extra.counties[0].0).unwrap();
    for (i, &k) in old.lands().iter().enumerate() {
        if k == u16::MAX {
            continue;
        }
        let (c, r) = (i as i32 % old.terrain.cols + dc, i as i32 / old.terrain.cols + dr);
        let to = r as usize * big.terrain.cols as usize + c as usize;
        assert_eq!(own[to] as usize, k as usize + first, "第 {c} 列第 {r} 行归谁变了");
        assert_eq!(big.terrain.ground_map()[to], old.terrain.ground_map()[i]);
    }
    for (a, b) in old.extra.counties.iter().zip(&big.extra.counties[first..]) {
        assert_eq!((&a.0, a.1 + dc, a.2 + dr, a.3), (&b.0, b.1, b.2, b.3));
    }
}

/// 每个地区单独都能开局：县城在自己的地上，不在图外。
#[test]
fn every_region_can_start_a_war() {
    for r in catalogue() {
        let n = compose(&choose(&r.id).unwrap()).unwrap();
        assert_eq!(n.extra.counties.len(), r.counties, "{}", r.name);
        let (own, cols) = (n.lands(), n.terrain.cols);
        for (i, c) in n.extra.counties.iter().enumerate() {
            let at = c.2 as usize * cols as usize + c.1 as usize;
            assert_eq!(own[at] as usize, i, "{}的{}县城不在自己县里", r.name, c.0);
            assert_ne!(n.terrain.ground_map()[at], OUTSIDE, "{}", c.0);
            assert!(n.extra.works.iter().any(|w| w.0 == c.4 && w.3 > 0.0), "{}的{}没有工业", r.name, c.0);
        }
    }
}

#[test]
fn a_joined_map_can_be_played() {
    let Ok(v) = choose("安徽+江苏+上海") else { return eprintln!("没有地区文件，跳过") };
    let n = Nation::load_war(&spec(&v)).unwrap();
    let mut g = Grand::new(&n, 1);
    for _ in 0..50 {
        g.advance();
    }
    assert!(g.world.tick >= 50);
}
