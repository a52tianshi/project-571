//! 浙江战争测速和走势：所有势力都用 AI。用法：grand_probe [地图] [天数] [种子]
use project571_rs::{engine::*, grand::*, nation::Nation};
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let map = Nation::load_war(a.first().map_or("data/zhejiang.map", |v| v)).expect("地图");
    let days: f64 = a.get(1).and_then(|v| v.parse().ok()).unwrap_or(5.0);
    let mut g = Grand::new(&map, a.get(2).and_then(|v| v.parse().ok()).unwrap_or(1));
    let mut s: Vec<Staff> = (0..g.powers.len()).map(|k| Staff::new(Faction(k as u8), true)).collect();
    let (mut plan, mut eng, mut sailed) = (Vec::new(), Vec::new(), 0);
    let end = (days * DAY) as i32;
    for t in 0..=end {
        if t % (end / 10).max(1) == 0 || g.world.winner.is_some() {
            let sh = g.shares();
            let mut top: Vec<usize> = (0..sh.len()).filter(|&k| sh[k] > 0.0).collect();
            top.sort_by(|&a, &b| sh[b].total_cmp(&sh[a]));
            let best: Vec<String> = top.iter().take(5).map(|&k| format!("{} {:.0}%", g.powers[k].name, sh[k] * 100.0)).collect();
            println!("第 {:.1} 天 剩 {} 家 {} 连 水上 {} 溃退 {} 阵亡 {} 部署 {} 营 | {}", t as f64 / DAY, top.len(), g.world.units.len(), sailed, g.world.routing.len(), g.world.losses.values().sum::<i32>(), g.powers.iter().map(|p| p.raised).sum::<u32>(), best.join(" "));
        }
        if g.world.winner.is_some() { println!("{}", g.world.win_reason); break }
        let c = Instant::now();
        for x in &mut s { x.command(&mut g) }
        plan.push(c.elapsed().as_secs_f64() * 1e3);
        let c = Instant::now();
        g.advance();
        eng.push(c.elapsed().as_secs_f64() * 1e3);
        sailed = g.world.units.iter().filter(|u| g.world.terrain.ground(u.pos) == 1).count();
    }
    for (n, v) in [("参谋", &mut plan), ("引擎", &mut eng)] { v.sort_by(f64::total_cmp); println!("{n}：中位 {:.1} 九成 {:.1} 最慢 {:.0} 毫秒", v[v.len() / 2], v[v.len() * 9 / 10], v[v.len() - 1]) }
}
