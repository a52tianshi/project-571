//! 大地图 AI 接口和复盘：分派摊得匀、下属跟首领同派、同一种子结果一样、复盘存了读得回来。
use project571_rs::{brains, chronicle::*, grand::*, nation::Nation};

#[test]
fn every_school_gets_its_share_and_games_repeat() {
    let map = Nation::load_war("data/zhejiang.map").unwrap();
    let run = || {
        let g = play(&map, 7, 12.0, &[], None, |_| ()).unwrap();
        (g.shares(), g.ai.clone(), g.world.units.len(), g.lords.iter().map(|l| (l.raised, l.lost)).collect::<Vec<_>>())
    };
    let (a, b) = std::thread::scope(|s| {
        let x = s.spawn(run);
        (run(), x.join().unwrap())
    });
    assert_eq!(a, b, "同一个种子，两局一模一样");
    let ids = brains::ids();
    // 开局摊匀；以后归顺的人改用首领那一派，所以只看开局
    let mut g = Grand::new(&map, 7);
    enlist(&mut Vec::new(), &mut g);
    for id in &ids {
        let n = g.ai[..80].iter().filter(|x| *x == id).count();
        assert!((80 / ids.len()..=80 / ids.len() + 1).contains(&n), "{id} 分到 {n} 个县");
    }
    assert!(a.3.iter().map(|x| x.0).sum::<u32>() > 10, "各派都会征兵打仗");
}

#[test]
fn subordinates_follow_the_heads_school() {
    let map = Nation::load_war("data/zhejiang.map").unwrap();
    let mut g = Grand::new(&map, 3);
    let mut staff = Vec::new();
    enlist(&mut staff, &mut g);
    let a = 0;
    let b = (0..80).find(|&k| g.ai[k] != g.ai[a]).unwrap();
    g.lords[b].up = Some(a as u16);
    enlist(&mut staff, &mut g);
    assert_eq!(g.ai[a], g.ai[b]);
}

#[test]
fn a_recorded_game_reads_back() {
    let map = Nation::load_war("data/zhejiang.map").unwrap();
    let dir = std::env::temp_dir().join(format!("p571-chronicle-{}", std::process::id()));
    let g = play(&map, 9, 8.0, &[], Some(&dir), |_| ()).unwrap();
    let shots = load(&dir.join("回放.p571w")).unwrap();
    let start = Grand::new(&map, 9).world.tick;
    assert_eq!(shots[0].tick, start);
    assert_eq!(shots.len() as i32, (g.world.tick - start) / FRAME + 1);
    let last = shots.last().unwrap();
    assert_eq!(last.tick, g.world.tick);
    assert_eq!(last.dots.len(), g.world.units.len());
    assert_eq!(last.towns.iter().map(|t| t.owner).collect::<Vec<_>>(), g.sites.iter().map(|s| s.owner.0).collect::<Vec<_>>());
    let n = (last.dots[0].col as i32, last.dots[0].row as i32);
    assert_eq!(n, project571_rs::engine::axial_to_offset(g.world.units[0].pos));
    for f in ["每日.csv", "攻城.csv", "决策.jsonl", "总结.md"] {
        assert!(std::fs::metadata(dir.join(f)).unwrap().len() > 100, "{f} 是空的");
    }
    // 半截文件：读到最后一块完整的为止
    let b = std::fs::read(dir.join("回放.p571w")).unwrap();
    std::fs::write(dir.join("半截.p571w"), &b[..b.len() - 50]).unwrap();
    let half = load(&dir.join("半截.p571w")).unwrap().len();
    assert!(half > 0 && half < shots.len());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 存档接着打，和没停过一样：太平少想、走不通的路都记在存档里
#[test]
fn resting_lords_resume_the_same() {
    let map = Nation::load_war("data/zhejiang.map").unwrap();
    let (mut g, mut staff) = (Grand::new(&map, 5), Vec::new());
    let run = |g: &mut Grand, staff: &mut Vec<Staff>, n: i32| {
        for _ in 0..n {
            enlist(staff, g);
            turn(staff, g);
            g.advance();
        }
    };
    run(&mut g, &mut staff, 2500);
    let body = project571_rs::save::freeze(&g, &staff, &Default::default()).unwrap();
    let mut back = project571_rs::save::thaw(project571_rs::save::card(&g, None), &body, &map).unwrap();
    run(&mut g, &mut staff, 900);
    run(&mut back.g, &mut back.staff, 900);
    let mark = |g: &Grand| g.world.units.iter().map(|u| (u.id.clone(), u.pos, u.strength.to_bits())).collect::<Vec<_>>();
    assert!(mark(&g) == mark(&back.g));
}
