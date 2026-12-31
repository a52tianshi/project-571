//! 全国地图加假部队：量内存和每回合耗时。
//! 用法：cargo run --release --example nation_probe -- [每方连数，默认 50000] [回合数，默认 200] [地图文件]
use project571_rs::engine::*;
use project571_rs::nation::*;
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: usize = a.first().map_or(50_000, |v| v.parse().unwrap());
    let ticks: usize = a.get(1).map_or(200, |v| v.parse().unwrap());
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    let map = Nation::load(a.get(2).map_or(MAP_FILE, |v| v)).expect("先用 scripts/nation/pack.py 生成 data/china.map");
    println!("读地图 {:.0} 毫秒：{}×{}，陆地 {} 万格", ms(t), map.terrain.cols, map.terrain.rows, land_cells(&map.terrain) / 10_000);
    let t = Instant::now();
    let mut w = mock_world(&map, n, 1);
    let count = |w: &World, f| w.units.iter().filter(|u| u.faction == f).count();
    println!("摆部队 {:.0} 毫秒：蓝 {} 红 {}", ms(t), count(&w, Faction::Blue), count(&w, Faction::Red));
    let (mut b, mut r) = (MockBrain::new(Faction::Blue), MockBrain::new(Faction::Red));
    let mut time = [Vec::new(), Vec::new(), Vec::new()];
    for k in 0..ticks {
        let t = Instant::now();
        let (ob, or) = (b.plan(&w), r.plan(&w));
        time[0].push(ms(t));
        let t = Instant::now();
        w.apply_orders(Faction::Blue, &ob);
        w.apply_orders(Faction::Red, &or);
        time[1].push(ms(t));
        let t = Instant::now();
        w.advance();
        time[2].push(ms(t));
        if k % (ticks / 8).max(1) == 0 {
            println!("第 {:>4} 回合 蓝 {} 红 {} 命令 {} 交火 {} 处 溃退 {} 本回合 {:.0}+{:.0}+{:.0} 毫秒", k, count(&w, Faction::Blue), count(&w, Faction::Red), ob.len() + or.len(), w.events.len(), w.routing.len(), time[0][k], time[1][k], time[2][k]);
        }
        if w.winner.is_some() {
            println!("{}", w.win_reason);
            break;
        }
    }
    for (name, v) in ["假 AI", "下命令", "引擎一回合"].iter().zip(&mut time) {
        v.sort_by(f64::total_cmp);
        println!("{name}：中位 {:.0} 九成以内 {:.0} 最慢 {:.0} 毫秒", v[v.len() / 2], v[v.len() * 9 / 10], v[v.len() - 1]);
    }
}
