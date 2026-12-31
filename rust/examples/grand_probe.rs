//! 大地图战争测速和平衡：两边都用 AI。用法：grand_probe [地图] [天数] [种子] [swap：南北对调]
use project571_rs::{engine::*, grand::*, nation::Nation};
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let map = Nation::load_as(a.first().map_or("data/zhejiang.map", |v| v), a.get(3).is_some()).expect("地图");
    let days: f64 = a.get(1).and_then(|v| v.parse().ok()).unwrap_or(5.0);
    let mut g = Grand::new(&map, a.get(2).and_then(|v| v.parse().ok()).unwrap_or(1));
    let mut s = [Staff::new(Faction::Blue, true), Staff::new(Faction::Red, true)];
    let (mut plan, mut eng) = (Vec::new(), Vec::new());
    let end = (days * DAY) as i32;
    for t in 0..=end {
        if t % (end / 12).max(1) == 0 || g.world.winner.is_some() {
            let n = |f| g.world.units.iter().filter(|u| u.faction == f).count();
            let own = |f| g.sites.iter().filter(|s| s.owner == f).count();
            println!("第 {:.1} 天 蓝 {} 连 {} 点 {:.0}% 部署 {} 营 | 红 {} 连 {} 点 {:.0}% 部署 {} 营 | 溃退 {} 损失 {}/{}", t as f64 / DAY, n(Faction::Blue), own(Faction::Blue), g.share(Faction::Blue) * 100.0, g.raised[0], n(Faction::Red), own(Faction::Red), g.share(Faction::Red) * 100.0, g.raised[1], g.world.routing.len(), g.world.blue_lost, g.world.red_destroyed);
        }
        if g.world.winner.is_some() { println!("{}", g.world.win_reason); break }
        let c = Instant::now();
        for x in &mut s { x.command(&mut g) }
        plan.push(c.elapsed().as_secs_f64() * 1e3);
        let c = Instant::now();
        g.advance();
        eng.push(c.elapsed().as_secs_f64() * 1e3);
    }
    for (n, v) in [("参谋", &mut plan), ("引擎", &mut eng)] { v.sort_by(f64::total_cmp); println!("{n}：中位 {:.1} 九成 {:.1} 最慢 {:.0} 毫秒", v[v.len() / 2], v[v.len() * 9 / 10], v[v.len() - 1]) }
}
