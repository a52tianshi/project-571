//! 联机房间：两人同一暗号进同一局，命令生效，看不见的敌军不下发，座位不能抢，掉线会停。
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
fn two_players_share_one_game_over_tcp() {
    let map = Arc::new(Nation::load("data/zhejiang.map").unwrap());
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let m = map.clone();
    std::thread::spawn(move || serve(l, m));

    let blue = join(&map, &addr, "测试", Faction::Blue).unwrap();
    // 对手没来：下了“开打”也不走
    blue.send(Cmd::Speed(60));
    blue.send(Cmd::Play(true));
    until("开打命令送到", || shot(&blue).playing);
    let tick = shot(&blue).tick;
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(shot(&blue).tick, tick);

    assert!(join(&map, &addr, "测试", Faction::Blue).err().unwrap().to_string().contains("已经有人"));
    let red = join(&map, &addr, "测试", Faction::Red).unwrap();
    until("两边都在往前走", || shot(&blue).tick > tick + 20 && shot(&red).tick > tick + 20);
    // 各看各的：对方的兵只有看得见的才发过来
    let (b, r) = (shot(&blue), shot(&red));
    let count = |s: &Shot, red: bool| s.dots.iter().filter(|d| d.red == red).count();
    assert!(count(&b, false) > 300 && count(&r, true) > 300);
    assert!(count(&b, true) < 100, "蓝方收到了 {} 个红方连", count(&b, true));

    drop(red);
    until("对手掉线", || !shot(&blue).here[1]);
    let tick = shot(&blue).tick;
    std::thread::sleep(Duration::from_millis(300));
    assert!(shot(&blue).tick <= tick + 1);
}
