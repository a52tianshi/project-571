//! 游戏本体：开一个 TCP 端口等两名指挥官连入，按回合推进一场对战。
//!
//! 用法：
//!   p571-match [--port 5800] [--size 100] [--max-ticks 2000] [--timeout-ms 2000] [--seed A,B]
//!              [--blue "<启动蓝方指挥官的命令>"] [--red "<启动红方指挥官的命令>"]
//!
//! 给了 --blue / --red 时，本程序会在开好端口后自动启动这两个进程，并通过环境变量
//! P571_ADDR（如 127.0.0.1:5800）和 P571_SIDE（blue / red）告诉它们连哪里、打哪方。
//! 不给就只等待：你可以在别的终端（或别的电脑）自己启动指挥官连进来。

use project571_rs::arena::{run_match, MatchConfig};
use std::net::TcpListener;
use std::process::{Child, Command};
use std::time::Duration;

fn main() {
    let mut cfg = MatchConfig::default();
    let mut port: u16 = 5800;
    let mut cmds: Vec<(String, String)> = Vec::new();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let v = args.get(i + 1).cloned().unwrap_or_default();
        match args[i].as_str() {
            "--port" => port = v.parse().expect("--port"),
            "--size" => cfg.units_per_side = v.parse().expect("--size"),
            "--max-ticks" => cfg.max_ticks = v.parse().expect("--max-ticks"),
            "--timeout-ms" => cfg.order_timeout = Duration::from_millis(v.parse().expect("--timeout-ms")),
            "--seed" => {
                let p: Vec<u64> = v.split(',').map(|x| x.trim().parse().expect("--seed A,B")).collect();
                cfg.seed = Some((p[0], *p.get(1).unwrap_or(&571)));
            }
            "--blue" => cmds.push(("blue".into(), v)),
            "--red" => cmds.push(("red".into(), v)),
            "-h" | "--help" => {
                println!("{}", include_str!("p571-match.rs").lines().take_while(|l| l.starts_with("//!")).map(|l| l.trim_start_matches("//!").trim_start()).collect::<Vec<_>>().join("\n"));
                return;
            }
            other => panic!("未知参数 {other}（--help 查看用法）"),
        }
        i += 2;
    }

    let listener = TcpListener::bind(("127.0.0.1", port)).expect("端口被占用？");
    let addr = listener.local_addr().unwrap();
    println!("[p571-match] 每方 {} 连，等待两名指挥官连入 {addr} …", cfg.units_per_side);

    let mut children: Vec<Child> = Vec::new();
    for (side, cmd) in &cmds {
        let child = Command::new("sh")
            .arg("-c")
            .arg(cmd)
            .env("P571_ADDR", addr.to_string())
            .env("P571_SIDE", side)
            .spawn()
            .unwrap_or_else(|e| panic!("启动 {side} 方指挥官失败：{e}"));
        println!("[p571-match] 已启动 {side} 方指挥官（pid {}）：{cmd}", child.id());
        children.push(child);
    }

    let started = std::time::Instant::now();
    let summary = run_match(listener, &cfg).expect("对战失败");
    let who = |f: Option<project571_rs::engine::Faction>| match f {
        Some(project571_rs::engine::Faction::Blue) => format!("蓝方（{}）", summary.blue.name),
        Some(project571_rs::engine::Faction::Red) => format!("红方（{}）", summary.red.name),
        None => "无".to_string(),
    };
    println!("[p571-match] 结束：第 {} 回合，胜方 {}，{}", summary.tick, who(summary.winner), summary.reason);
    println!("[p571-match] 剩余：蓝 {} 连 / 红 {} 连；耗时 {:.1}s", summary.blue_left, summary.red_left, started.elapsed().as_secs_f64());
    for (tag, s) in [("蓝", &summary.blue), ("红", &summary.red)] {
        println!("[p571-match] {tag}方 {}：命令 {} 条，被拒 {} 条，超时 {} 回合", s.name, s.orders, s.rejected, s.timeouts);
    }
    for mut c in children {
        let _ = c.wait();
    }
}
