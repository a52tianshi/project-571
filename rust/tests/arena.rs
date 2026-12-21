//! 竞技场协议测试：游戏本体与两个指挥官通过真实 TCP 连接对战，验证能打完、命令被接受、无超时。

use project571_rs::arena::*;
use project571_rs::engine::*;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

fn start_match(size: i32, max_ticks: i32) -> (String, thread::JoinHandle<MatchSummary>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let cfg = MatchConfig { units_per_side: size, max_ticks, order_timeout: Duration::from_secs(5), connect_timeout: Duration::from_secs(10), seed: Some((5, 7)), tick_ms: None };
    (addr, thread::spawn(move || run_match(listener, &cfg).unwrap()))
}

#[test]
fn two_builtin_bots_play_a_full_match_over_tcp() {
    let (addr, host) = start_match(30, 1500);
    let a = addr.clone();
    let blue = thread::spawn(move || run_bot(&a, "蓝·机动防御", Some(Faction::Blue), Doctrine::Counter, 1).unwrap());
    let red = thread::spawn(move || run_bot(&addr, "红·弱点突破", Some(Faction::Red), Doctrine::Spearhead, 2).unwrap());
    let s = host.join().unwrap();
    let (b, r) = (blue.join().unwrap(), red.join().unwrap());
    assert_eq!(b.side, Faction::Blue);
    assert_eq!(r.side, Faction::Red);
    assert!(s.winner.is_some() || s.tick == 1500, "应分出胜负或打满回合");
    assert_eq!(b.winner, s.winner);
    assert!(s.blue.orders > 0 && s.red.orders > 0, "双方都应下过命令");
    assert_eq!(s.blue.rejected + s.red.rejected, 0, "自带 AI 的命令不应被拒绝");
    assert_eq!(s.blue.timeouts + s.red.timeouts, 0);
}

/// 一个“手写”的最小客户端：验证协议字段、阵营分配，以及非法命令会被拒绝并在下一回合告知。
#[test]
fn hand_written_client_gets_rejections_for_illegal_orders() {
    let (addr, host) = start_match(10, 6);
    let a = addr.clone();
    let other = thread::spawn(move || run_bot(&a, "对手", None, Doctrine::Balanced, 3).unwrap());
    thread::sleep(Duration::from_millis(200));

    let stream = TcpStream::connect(&addr).unwrap();
    let mut w = stream.try_clone().unwrap();
    let mut r = BufReader::new(stream);
    writeln!(w, r#"{{"type":"hello","name":"手写","side":"red"}}"#).unwrap();
    let mut line = String::new();
    let mut saw_rejection = false;
    let mut ticks = 0;
    loop {
        line.clear();
        if r.read_line(&mut line).unwrap() == 0 {
            break;
        }
        let msg: ServerMsg = serde_json::from_str(&line).unwrap();
        match msg {
            ServerMsg::Welcome { side, .. } => assert_eq!(side, Faction::Red, "要求红方应被满足"),
            ServerMsg::Observe(obs) => {
                ticks += 1;
                if obs.rejected.iter().any(|x| x.contains("不是本方")) && obs.rejected.iter().any(|x| x.contains("只有炮兵")) {
                    saw_rejection = true;
                }
                // 故意下两条非法命令：指挥敌方部队、让步兵炮击
                let enemy = obs.units.iter().find(|u| u.faction != obs.you).unwrap();
                let my_inf = obs.units.iter().find(|u| u.faction == obs.you && u.kind == UnitKind::Infantry).unwrap();
                let orders = vec![
                    Order { unit: enemy.id.clone(), hold: true, ..Default::default() },
                    Order { unit: my_inf.id.clone(), bombard: Some(enemy.pos), ..Default::default() },
                ];
                let reply = ClientMsg::Orders { tick: obs.tick, orders };
                writeln!(w, "{}", serde_json::to_string(&reply).unwrap()).unwrap();
            }
            ServerMsg::End { tick, .. } => {
                assert_eq!(tick, 6);
                break;
            }
        }
    }
    let s = host.join().unwrap();
    other.join().unwrap();
    assert_eq!(ticks, 6);
    assert!(saw_rejection, "非法命令应在下一回合的 rejected 里告知");
    assert_eq!(s.red.rejected, 12, "6 回合 × 2 条非法命令");
}

/// 实时模式：一方是每回合睡 150ms 的慢指挥官，游戏本体仍按每回合 20ms 推进，不被拖慢；慢的一方命令迟到、局面被跳过。
#[test]
fn realtime_engine_is_not_slowed_by_a_slow_controller() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let cfg = MatchConfig {
        units_per_side: 30,
        max_ticks: 60,
        order_timeout: Duration::from_secs(5),
        connect_timeout: Duration::from_secs(10),
        seed: Some((9, 9)),
        tick_ms: Some(20),
    };
    let host = thread::spawn(move || run_match(listener, &cfg).unwrap());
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
            if r.read_line(&mut line).unwrap() == 0 {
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
    let started = std::time::Instant::now();
    let s = host.join().unwrap();
    let elapsed = started.elapsed();
    fast.join().unwrap();
    slow.join().unwrap();
    assert_eq!(s.tick, 60);
    // 60 回合 × 20ms ≈ 1.2s；若被慢方（每回合 150ms）拖住会是约 9s
    assert!(elapsed < Duration::from_secs(4), "游戏本体被慢指挥官拖慢了：{elapsed:?}");
    assert!(s.blue.lag_max >= 3, "慢方的命令应明显迟到，lag_max={}", s.blue.lag_max);
    assert!(s.red.lag_max <= 2, "快方的命令应基本准时，lag_max={}", s.red.lag_max);
}
