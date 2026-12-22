//! 竞技场协议测试：游戏本体与指挥官通过真实 TCP 连接实时对战。

use project571_rs::arena::*;
use project571_rs::engine::*;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

fn start_match(size: i32, max_ticks: i32, tick_ms: u64) -> (String, thread::JoinHandle<MatchSummary>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let cfg = MatchConfig { units_per_side: size, max_ticks, tick_ms, connect_timeout: Duration::from_secs(10), seed: Some((5, 7)) };
    (addr, thread::spawn(move || run_match(listener, &cfg).unwrap()))
}

#[test]
fn two_builtin_bots_play_a_full_match_over_tcp() {
    let (addr, host) = start_match(30, 800, 5);
    let a = addr.clone();
    let blue = thread::spawn(move || run_bot(&a, "蓝·机动防御", Some(Faction::Blue), Doctrine::Counter, 1).unwrap());
    let red = thread::spawn(move || run_bot(&addr, "红·弱点突破", Some(Faction::Red), Doctrine::Spearhead, 2).unwrap());
    let s = host.join().unwrap();
    let (b, r) = (blue.join().unwrap(), red.join().unwrap());
    assert_eq!(b.side, Faction::Blue);
    assert_eq!(r.side, Faction::Red);
    assert!(s.winner.is_some() || s.tick == 800, "应分出胜负或打满回合");
    assert_eq!(b.winner, s.winner);
    assert!(s.blue.orders > 0 && s.red.orders > 0, "双方都应下过命令");
    // 实时模式下少量命令会因局面已变而被拒，但不应成为常态
    assert!(s.blue.rejected * 20 < s.blue.orders && s.red.rejected * 20 < s.red.orders, "被拒比例过高：{:?} {:?}", s.blue, s.red);
}

/// 手写的最小客户端：验证阵营分配，以及非法命令会被拒绝并在之后的局面里告知。
#[test]
fn hand_written_client_gets_rejections_for_illegal_orders() {
    let (addr, host) = start_match(10, 8, 100);
    let a = addr.clone();
    let other = thread::spawn(move || run_bot(&a, "对手", None, Doctrine::Balanced, 3).unwrap());
    thread::sleep(Duration::from_millis(200));

    let stream = TcpStream::connect(&addr).unwrap();
    let mut w = stream.try_clone().unwrap();
    let mut r = BufReader::new(stream);
    writeln!(w, r#"{{"type":"hello","name":"手写","side":"red"}}"#).unwrap();
    let mut line = String::new();
    let (mut saw_not_mine, mut saw_not_art) = (false, false);
    let mut observed = 0;
    loop {
        line.clear();
        if r.read_line(&mut line).unwrap() == 0 {
            break;
        }
        match serde_json::from_str::<ServerMsg>(&line).unwrap() {
            ServerMsg::Welcome { side, rules, .. } => {
                assert_eq!(side, Faction::Red, "要求红方应被满足");
                assert_eq!(rules.tick_ms, 100);
            }
            ServerMsg::Observe(obs) => {
                observed += 1;
                saw_not_mine |= obs.rejected.iter().any(|x| x.contains("不是本方"));
                saw_not_art |= obs.rejected.iter().any(|x| x.contains("只有炮兵"));
                // 敌方部队的意图应被遮掉
                assert!(obs.units.iter().filter(|u| u.faction != obs.you).all(|u| u.path.is_empty() && u.bombard_target.is_none()));
                // 战争迷雾：开局双方相距很远，看不见任何敌军
                assert!(obs.units.iter().all(|u| u.faction == obs.you), "开局不应看见敌军");
                // 敌方部队 ID 按固定规则命名，看不见也能猜到
                let enemy_id = if obs.you == Faction::Red { "b-inf-001" } else { "r-inf-001" };
                let my_inf = obs.units.iter().find(|u| u.faction == obs.you && u.kind == UnitKind::Infantry).unwrap();
                let orders = vec![
                    Order { unit: enemy_id.into(), hold: true, ..Default::default() },
                    Order { unit: my_inf.id.clone(), bombard: Some(my_inf.pos.neighbors()[0]), ..Default::default() },
                ];
                writeln!(w, "{}", serde_json::to_string(&ClientMsg::Orders { tick: obs.tick, orders }).unwrap()).unwrap();
            }
            ServerMsg::Frame(_) => panic!("指挥官不应收到观众局面"),
            ServerMsg::End { tick, .. } => {
                assert_eq!(tick, 8);
                break;
            }
            other => panic!("指挥官不应收到大厅消息：{other:?}"),
        }
    }
    let s = host.join().unwrap();
    other.join().unwrap();
    assert!(observed >= 4, "应收到多份局面，实际 {observed}");
    assert!(saw_not_mine && saw_not_art, "非法命令应在之后的局面里告知");
    assert!(s.red.rejected >= 4);
}

/// 一方是每回合睡 150ms 的慢指挥官：游戏本体仍按每回合 20ms 推进，不被拖慢；慢方命令迟到。
#[test]
fn realtime_engine_is_not_slowed_by_a_slow_controller() {
    let (addr, host) = start_match(30, 60, 20);
    let a = addr.clone();
    let fast = thread::spawn(move || run_bot(&a, "快", Some(Faction::Red), Doctrine::Balanced, 4).unwrap());
    thread::sleep(Duration::from_millis(100));
    let slow = thread::spawn(move || {
        let stream = TcpStream::connect(&addr).unwrap();
        let mut w = stream.try_clone().unwrap();
        let mut r = BufReader::new(stream);
        writeln!(w, r#"{{"type":"hello","name":"慢","side":"blue"}}"#).unwrap();
        let mut line = String::new();
        loop {
            line.clear();
            if r.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            match serde_json::from_str::<ServerMsg>(&line).unwrap() {
                ServerMsg::Observe(obs) => {
                    thread::sleep(Duration::from_millis(150));
                    let _ = writeln!(w, "{}", serde_json::to_string(&ClientMsg::Orders { tick: obs.tick, orders: vec![] }).unwrap());
                }
                ServerMsg::End { .. } => break,
                _ => {}
            }
        }
    });
    let started = Instant::now();
    let s = host.join().unwrap();
    let elapsed = started.elapsed();
    fast.join().unwrap();
    slow.join().unwrap();
    assert_eq!(s.tick, 60);
    // 60 回合 × 20ms ≈ 1.2s；若被慢方（每回合 150ms）拖住会是约 9s
    assert!(elapsed < Duration::from_secs(4), "游戏本体被慢指挥官拖慢了：{elapsed:?}");
    assert!(s.blue.lag_max >= 3, "慢方的命令应明显迟到，lag_max={}", s.blue.lag_max);
    // 小规模局面能被系统网络缓冲吸收，未必出现“替换”；大规模时才会（见 2500 档实测）
    assert!(s.red.lag_max <= 3, "快方的命令应基本准时，lag_max={}", s.red.lag_max);
    let (_, _, _, worst) = s.timing.engine_percentiles_ms();
    assert!(worst < 50.0, "游戏本体单回合不应被拖慢：最慢 {worst:.1}ms");
}
