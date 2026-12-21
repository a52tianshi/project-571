//! 自带 AI 指挥官：连上游戏本体，用内置流派指挥一方。
//!
//! 用法：
//!   p571-bot [--addr 127.0.0.1:5800] [--side blue|red] [--doctrine counter] [--name 名字] [--seed 1]
//!
//! --addr / --side 不给时读环境变量 P571_ADDR / P571_SIDE（由 p571-match --blue/--red 启动时自动设置）。
//! 流派：balanced（均衡）、spearhead（弱点突破）、dispersed（分散）、attrition（消耗）、counter（机动防御）。

use project571_rs::arena::{parse_side, run_bot};
use project571_rs::engine::Doctrine;

fn main() {
    let mut addr = std::env::var("P571_ADDR").unwrap_or_else(|_| "127.0.0.1:5800".into());
    let mut side = std::env::var("P571_SIDE").ok().and_then(|s| parse_side(&s));
    let mut doctrine = Doctrine::Balanced;
    let mut name: Option<String> = None;
    let mut seed: u64 = 1;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let v = args.get(i + 1).cloned().unwrap_or_default();
        match args[i].as_str() {
            "--addr" => addr = v,
            "--side" => side = parse_side(&v),
            "--doctrine" => doctrine = Doctrine::parse(&v).unwrap_or_else(|| panic!("未知流派 {v}")),
            "--name" => name = Some(v),
            "--seed" => seed = v.parse().expect("--seed"),
            other => panic!("未知参数 {other}"),
        }
        i += 2;
    }
    let name = name.unwrap_or_else(|| format!("自带AI·{}", doctrine.name()));
    match run_bot(&addr, &name, side, doctrine, seed) {
        Ok(s) => eprintln!("[p571-bot {name}] 结束：我方 {:?}，第 {} 回合，胜方 {:?}，共发命令 {} 条", s.side, s.ticks, s.winner, s.orders_sent),
        Err(e) => {
            eprintln!("[p571-bot {name}] 出错：{e}");
            std::process::exit(1);
        }
    }
}
