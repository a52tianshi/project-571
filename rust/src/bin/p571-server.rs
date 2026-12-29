//! 对战服务器：部署在公网服务器上的匹配器 + 监控后台（见 `server.rs` 与 `docs/server.md`）。
//!
//! 用法：
//!   p571-server [--game 0.0.0.0:5710] [--admin 0.0.0.0:5711] [--tick-ms 200] [--max-ticks 2688]
//!               [--size 100] [--max-size 250] [--max-rooms 6] [--wait 300] [--password-file 路径]
//!               [--replays 目录（默认 ./replays，off 不存）] [--replay-keep 1000]
//!
//! 每局结束后存一份复盘（.p571，全知画面），后台端口上 GET /replays 列出、GET /replays/<文件> 下载。
//! --wait：房间多久没动静自动关闭（秒）：没人开局 / 没人操作，或对局中双方都没下命令。
//! 后台密码：环境变量 P571_ADMIN_PASSWORD 或 --password-file 指定的文件（第一行）；都没有就不设密码。
//! 自带 AI 对手由同目录的 p571-bot 进程提供（hello 里带 "vs": "encircle"，可选 ID 见 docs/rules.md 第 10 节）。
use project571_rs::server::{run_server, ServerConfig};

fn main() {
    let mut cfg = ServerConfig { admin_password: std::env::var("P571_ADMIN_PASSWORD").ok().filter(|p| !p.is_empty()), ..ServerConfig::default() };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let v = args.get(i + 1).cloned().unwrap_or_default();
        match args[i].as_str() {
            "--game" => cfg.game_addr = v,
            "--admin" => cfg.admin_addr = v,
            "--tick-ms" => cfg.tick_ms = v.parse().expect("--tick-ms"),
            "--max-ticks" => cfg.max_ticks = v.parse().expect("--max-ticks"),
            "--size" => cfg.default_size = v.parse().expect("--size"),
            "--max-size" => cfg.max_size = v.parse().expect("--max-size"),
            "--max-rooms" => cfg.max_rooms = v.parse().expect("--max-rooms"),
            "--wait" => cfg.wait_secs = v.parse().expect("--wait"),
            "--replays" => cfg.replay_dir = if v == "off" { None } else { Some(v.into()) },
            "--replay-keep" => cfg.replay_keep = v.parse().expect("--replay-keep"),
            "--password-file" => {
                let text = std::fs::read_to_string(&v).unwrap_or_else(|e| panic!("读不了密码文件 {v}：{e}"));
                cfg.admin_password = text.lines().next().map(|l| l.trim().to_string()).filter(|p| !p.is_empty());
            }
            "-h" | "--help" => {
                println!("{}", include_str!("p571-server.rs").lines().take_while(|l| l.starts_with("//!")).map(|l| l.trim_start_matches("//!").trim_start()).collect::<Vec<_>>().join("\n"));
                return;
            }
            other => panic!("未知参数 {other}（--help 查看用法）"),
        }
        i += 2;
    }
    if let Err(e) = run_server(cfg) {
        eprintln!("[p571-server] 启动失败：{e}");
        std::process::exit(1);
    }
}
