//! 浙江战争测速和走势：所有势力都用 AI。用法：grand_probe [地图] [天数] [种子]
use project571_rs::{grand::*, nation::Nation};
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let map = Nation::load_war(a.first().map_or("data/zhejiang.map", |v| v)).expect("地图");
    let days: f64 = a.get(1).and_then(|v| v.parse().ok()).unwrap_or(5.0);
    let mut g = Grand::new(&map, a.get(2).and_then(|v| v.parse().ok()).unwrap_or(1));
    let mut s: Vec<Staff> = Vec::new();
    let (mut plan, mut eng, mut sailed) = (Vec::new(), Vec::new(), 0);
    let end = (days * DAY) as i32;
    for t in 0..=end {
        if t % (end / 10).max(1) == 0 || g.world.winner.is_some() {
            let sh = g.shares();
            let mut top: Vec<usize> = (0..sh.len()).filter(|&k| sh[k] > 0.0).collect();
            top.sort_by(|&a, &b| sh[b].total_cmp(&sh[a]));
            let best: Vec<String> = top.iter().take(5).map(|&k| {
                let fam: Vec<u16> = (0..g.lords.len() as u16).filter(|&x| !g.lords[x as usize].out && g.head(x).0 as usize == k).collect();
                let deep = fam.iter().map(|&x| { let (mut n, mut y) = (1, x); while let Some(u) = g.lords[y as usize].up { y = u; n += 1 } n }).max().unwrap_or(0);
                let (own, idle) = ((0..g.sites.len()).filter(|&i| g.sites[i].owner.0 as usize == k).count(), (0..g.sites.len()).filter(|&i| g.sites[i].owner.0 as usize == k && g.taxed(i).is_none()).count());
                format!("{} {:.0}%（{}县{}没收税 {}人{deep}层 首领{}营）", g.lords[k].name, sh[k] * 100.0, own, idle, fam.len(), g.battalions(k as u16))
            }).collect();
            println!("第 {:.1} 天 剩 {} 家 {} 连 水上 {} 溃退 {} 阵亡 {} 部署 {} 营 | {}", t as f64 / DAY, top.len(), g.world.units.len(), sailed, g.world.routing.len(), g.world.losses.values().sum::<i32>(), g.lords.iter().map(|p| p.raised).sum::<u32>(), best.join(" "));
        }
        if g.world.winner.is_some() { println!("{}", g.world.win_reason); break }
        let c = Instant::now();
        enlist(&mut s, &mut g);
        for x in &mut s { x.command(&mut g) }
        plan.push(c.elapsed().as_secs_f64() * 1e3);
        let c = Instant::now();
        g.advance();
        eng.push(c.elapsed().as_secs_f64() * 1e3);
        sailed = g.world.units.iter().filter(|u| g.world.terrain.ground(u.pos) == 1).count();
    }
    let sum = |f: &dyn Fn(&Lord) -> f64| g.lords.iter().map(f).sum::<f64>();
    let stock: f64 = g.sites.iter().map(|s| s.pool / s.cap()).sum::<f64>() / g.sites.len() as f64;
    println!("开销：人力 {:.0} 工业 {:.0}，其中补充 {:.0} / {:.0}；补给 {:.0} 工业；金库剩 {:.0}，县里存着 {:.0}；人力攒满 {:.0}%；军阀 {} 个", sum(&|l| l.spent[0]), sum(&|l| l.spent[1]), sum(&|l| l.refilled[0]), sum(&|l| l.refilled[1]), sum(&|l| l.fed), sum(&|l| l.industry), g.sites.iter().map(|s| s.tax).sum::<f64>(), stock * 100.0, g.lords.len());
    for (n, v) in [("参谋", &mut plan), ("引擎", &mut eng)] { v.sort_by(f64::total_cmp); println!("{n}：中位 {:.1} 九成 {:.1} 最慢 {:.0} 毫秒", v[v.len() / 2], v[v.len() * 9 / 10], v[v.len() - 1]) }
}
