//! 浙江战争的联机服务器，没有画面。每个暗号一局，两人填同样的暗号、各选一方就进同一局。
//! 用法：p571-grand-server [监听地址，默认 0.0.0.0:5712] [地图，默认 data/zhejiang.map]
use project571_rs::{nation::Nation, room};
fn main() -> std::io::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let map = Nation::load(a.get(1).map_or("data/zhejiang.map", |v| v))?;
    let l = std::net::TcpListener::bind(a.first().cloned().unwrap_or_else(|| format!("0.0.0.0:{}", room::PORT)))?;
    println!("浙江战争服务器：{}", l.local_addr()?);
    room::serve(l, map.into())
}
