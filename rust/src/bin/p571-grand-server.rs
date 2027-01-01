//! 大地图战争的联机服务器，没有画面。每个暗号一局，几个人填同样的暗号、各选一个县就进同一局，没人选的县归 AI。
//! 用法：p571-grand-server [监听地址，默认 0.0.0.0:5712] [地图，默认 data/three.map（浙江、江西、福建）]
use project571_rs::{nation::{war_name, Nation, WAR_MAPS}, room};
fn main() -> std::io::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let map = Nation::load_war(a.get(1).map_or(WAR_MAPS[0].2, |v| v))?;
    let l = std::net::TcpListener::bind(a.first().cloned().unwrap_or_else(|| format!("0.0.0.0:{}", room::PORT)))?;
    println!("{}服务器：{}", war_name(map.towns.len()), l.local_addr()?);
    room::serve(l, map.into())
}
