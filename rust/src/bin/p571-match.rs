//! 游戏本体：开一个 TCP 端口等两名指挥官连入，按固定节奏实时推进一场对战。
//!
//! 用法：
//!   p571-match [--port 5800] [--size 100] [--max-ticks 2688] [--tick-ms 100] [--seed A,B] [--replay 文件.p571]
//!              [--blue "<启动蓝方指挥官的命令>"] [--red "<启动红方指挥官的命令>"]
//!
//! 实时结算：每 --tick-ms 毫秒推进一回合，不等任何一方。每回合只执行已经送到的命令，
//! 命令晚了就晚几回合生效（AI 慢是 AI 自己的问题）。
//!
//! 给了 --blue / --red 时，本程序会在开好端口后自动启动这两个进程，并通过环境变量
//! P571_ADDR（如 127.0.0.1:5800）和 P571_SIDE（blue / red）告诉它们连哪里、打哪方。
//! 不给就只等待：你可以在别的终端（或别的电脑）自己启动指挥官连进来。
//!
//! 打战役：加 --campaign wenzhou1941（温州 1941；蓝 = 日军，红 = 国军，忽略 --size 和 --max-ticks）。
//!
//! 给了 --replay 时，自带 AI（p571-bot）有编制的（ai-指挥链）会同时记下指挥链，存在 `<复盘>.chain.txt`，回放时右边显示各编队的状态和命令。
//!
//! 主机模式（给观众看，桌面观战程序就是这样启动本体的）：
//!   p571-match --host [--port 5800] [--size 100] [--blue-ai encircle] [--red-ai counter]
//!              [--blue "<自定义蓝方指挥官命令>"] [--red "<自定义红方指挥官命令>"]
//!              [--tick-ms 1000] [--play] [--exit-when-alone]
//!   本体自己启动双方指挥官（默认自带 AI，--blue / --red 可换成你写的程序），
//!   观众连到 --port 后可暂停、调速、单步、重开、换流派。启动后第一行输出 `P571_HOST <地址>`。

use project571_rs::arena::{run_match, MatchConfig, SideStats};
use project571_rs::engine::Faction;
use project571_rs::replay::{merge_chain, CHAIN_ENV};
use project571_rs::host::{ai_id, run_host, Commander, HostConfig};
use std::net::TcpListener;
use std::process::Command;

/// 一方指挥官进程临时记指挥链的文件，打完合并后删掉。
fn chain_part(replay: &std::path::Path, side: &str) -> std::path::PathBuf {
    let abs = std::path::absolute(replay).unwrap_or_else(|_| replay.to_path_buf());
    format!("{}.chain.{side}.tmp", abs.display()).into()
}

fn main() {
    let mut cfg = MatchConfig::default();
    let mut port: u16 = 5800;
    let mut cmds: Vec<(String, String)> = Vec::new();
    let mut host = false;
    let mut hcfg = HostConfig::default();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let v = args.get(i + 1).cloned().unwrap_or_default();
        match args[i].as_str() {
            "--host" | "--play" | "--exit-when-alone" => {
                match args[i].as_str() {
                    "--host" => host = true,
                    "--play" => hcfg.start_paused = false,
                    _ => hcfg.exit_when_alone = true,
                }
                i += 1;
                continue;
            }
            "--blue-ai" => hcfg.blue = Commander::Builtin(ai_id(&v, "encircle")),
            "--red-ai" => hcfg.red = Commander::Builtin(ai_id(&v, "counter")),
            "--port" => port = v.parse().expect("--port"),
            "--size" => cfg.units_per_side = v.parse().expect("--size"),
            "--max-ticks" => cfg.max_ticks = v.parse().expect("--max-ticks"),
            "--tick-ms" => cfg.tick_ms = v.parse().expect("--tick-ms"),
            "--seed" => {
                let p: Vec<u64> = v.split(',').map(|x| x.trim().parse().expect("--seed A,B")).collect();
                cfg.seed = Some((p[0], *p.get(1).unwrap_or(&571)));
            }
            "--terrain" => {
                assert!(v == "flat" || v == "hills", "--terrain flat 或 hills");
                cfg.hills = v == "hills";
                hcfg.hills = cfg.hills;
            }
            "--campaign" => {
                let c = project571_rs::campaign::by_id(&v).unwrap_or_else(|| panic!("没有战役 {v}，可选：{}", project571_rs::campaign::ALL.iter().map(|c| c.id).collect::<Vec<_>>().join("、")));
                cfg.campaign = Some(c);
                hcfg.campaign = Some(c);
            }
            "--replay" => cfg.replay = Some(v.into()),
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

    if host {
        hcfg.units_per_side = cfg.units_per_side;
        hcfg.max_ticks = if cfg.max_ticks == MatchConfig::default().max_ticks { i32::MAX } else { cfg.max_ticks };
        if args.iter().any(|a| a == "--tick-ms") {
            hcfg.tick_ms = cfg.tick_ms;
        }
        for (side, cmd) in cmds {
            let c = Commander::Cmd(cmd);
            if side == "blue" { hcfg.blue = c } else { hcfg.red = c }
        }
        println!("P571_HOST {addr}");
        use std::io::Write;
        let _ = std::io::stdout().flush();
        eprintln!("[p571-match] 主机模式：每方 {} 连，观众请连接 {addr}", hcfg.units_per_side);
        run_host(listener, hcfg).expect("主机模式出错");
        return;
    }
    println!("[p571-match] 每方 {} 连，每回合 {} ms，等待两名指挥官连入 {addr} …", cfg.units_per_side, cfg.tick_ms);

    for (side, cmd) in &cmds {
        let mut c = Command::new("sh");
        if let Some(p) = &cfg.replay {
            c.env(CHAIN_ENV, chain_part(p, side));
        }
        let child = c
            .arg("-c")
            .arg(cmd)
            .env("P571_ADDR", addr.to_string())
            .env("P571_SIDE", side)
            .spawn()
            .unwrap_or_else(|e| panic!("启动 {side} 方指挥官失败：{e}"));
        println!("[p571-match] 已启动 {side} 方指挥官（pid {}）：{cmd}", child.id());
        // 子进程交给操作系统回收：游戏本体结束时会关闭连接，指挥官读到 end / EOF 后自行退出
        std::mem::forget(child);
    }

    let started = std::time::Instant::now();
    let summary = run_match(listener, &cfg).expect("对战失败");
    let who = |f: Option<Faction>| match f {
        Some(Faction::Blue) => format!("蓝方（{}）", summary.blue.name),
        Some(Faction::Red) => format!("红方（{}）", summary.red.name),
        None => "无".to_string(),
    };
    println!("[p571-match] 结束：第 {} 回合，胜方 {}，{}", summary.tick, who(summary.winner), summary.reason);
    println!("[p571-match] 剩余：蓝 {} 连 / 红 {} 连；耗时 {:.1}s", summary.blue_left, summary.red_left, started.elapsed().as_secs_f64());
    if let Some(p) = &cfg.replay {
        // 双方各自记的指挥链合成一份侧车文件，回放时右边显示
        let part = |side: &str| std::fs::read_to_string(chain_part(p, side)).ok();
        let (b, r) = (part("blue"), part("red"));
        let side_file = format!("{}.chain.txt", p.display());
        match merge_chain((&summary.blue.name, b.as_deref()), (&summary.red.name, r.as_deref())) {
            Some(text) => {
                if let Err(e) = std::fs::write(&side_file, text) {
                    eprintln!("[p571-match] 指挥链没存成：{e}");
                }
            }
            // 同名录像重录、这次双方都没有编制：别留着上一局的指挥链
            None => {
                let _ = std::fs::remove_file(&side_file);
            }
        }
        for side in ["blue", "red"] {
            let _ = std::fs::remove_file(chain_part(p, side));
        }
        println!("[p571-match] 复盘：{}（战报在旁边的 _战报.md；桌面客户端 --replay 打开）", p.display());
    }
    let tm = &summary.timing;
    if tm.rounds > 0 {
        let per = |ns: u128| ns as f64 / tm.rounds as f64 / 1e6;
        println!(
            "[p571-match] 游戏本体每回合平均：取命令 {:.2} ms｜执行命令 {:.2} ms｜纯结算 {:.2} ms｜发布局面 {:.2} ms",
            per(tm.collect_ns), per(tm.apply_ns), per(tm.advance_ns), per(tm.publish_ns)
        );
        let (p50, p95, p99, mx) = tm.engine_percentiles_ms();
        println!("[p571-match] 游戏本体每回合总耗时：中位数 {p50:.2} ms｜P95 {p95:.2} ms｜P99 {p99:.2} ms｜最大 {mx:.2} ms");
    }
    let line = |tag: &str, s: &SideStats| {
        println!(
            "[p571-match] {tag}方 {}：命令 {} 条，被拒 {} 条，{} 回合没送到命令，命令平均晚 {:.2} 回合生效（最多 {}），读得慢被替换掉的局面 {} 份",
            s.name, s.orders, s.rejected, s.idle_rounds, s.lag_avg(), s.lag_max, s.skipped_observations
        )
    };
    line("蓝", &summary.blue);
    line("红", &summary.red);
}
