//! 联机房间：几个人同一暗号进同一局，命令生效，看不见的敌军不下发，座位不能抢；掉线先停，接着打就由 AI 代管。
use project571_rs::engine::Faction;
use project571_rs::nation::Nation;
use project571_rs::room::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(20), "等不到：{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn shot(m: &Mail) -> Arc<Shot> {
    m.shot.lock().unwrap().clone()
}

#[test]
fn players_share_one_game_over_tcp() {
    let map = Arc::new(Nation::load_war("data/zhejiang.map").unwrap());
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let m = map.clone();
    std::thread::spawn(move || serve(l, m));
    let id = |n: &str| Faction(map.extra.counties.iter().position(|c| c.0 == n).unwrap() as u8);
    let (wz, hz) = (id("温州市区"), id("杭州市区"));

    let a = join(&map, &addr, "测试", wz).unwrap();
    assert!(!shot(&a).playing, "开局先停着");
    assert!(join(&map, &addr, "测试", wz).err().unwrap().to_string().contains("已经有人"));
    assert!(join(&map, &addr, "测试", Faction(200)).is_err());
    let b = join(&map, &addr, "测试", hz).unwrap();
    until("看到对方进来", || shot(&a).powers[hz.0 as usize].player == Some(true));

    a.send(Cmd::Speed(60));
    a.send(Cmd::Play(true));
    until("两边都在往前走", || shot(&a).tick > 150 && shot(&b).tick > 150);
    // 各看各的：对方的兵、对方的人力都不发过来
    let s = shot(&a);
    assert!(s.books.units >= 12 && s.dots.iter().filter(|d| d.who == wz.0).count() == s.books.units);
    assert_eq!(s.dots.iter().filter(|d| d.who == hz.0).count(), 0);
    assert!(s.towns.iter().all(|t| (t.pool >= 0.0) == (t.owner == wz.0)));

    drop(b);
    until("对手掉线，停下来", || shot(&a).powers[hz.0 as usize].player == Some(false) && !shot(&a).playing);
    let tick = shot(&a).tick;
    a.send(Cmd::Play(true));
    until("接着打，由 AI 代管", || shot(&a).tick > tick + 20);
}
