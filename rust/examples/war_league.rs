//! 大地图各派 AI 联赛。用法：war_league [--seeds 1,2,3] [--days 40] [--ai old,claude] [--save 文件夹] [--jobs 4] [--map data/three.map]
//! 每局所有的县轮流分给各派（富县穷县都摊匀），种子不同分法不同。得分 = 资源占比 ÷ 开局家数占比，1 是平均水平。
use project571_rs::{brains, chronicle::*, grand::DAY, nation::Nation};
use std::sync::Mutex;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str, d: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned().unwrap_or_else(|| d.into());
    let seeds: Vec<u64> = get("--seeds", "1,2,3,4").split(',').map(|x| x.parse().expect("种子")).collect();
    let days: f64 = get("--days", "40").parse().expect("天数");
    let all = brains::ids();
    let want = get("--ai", &all.join(","));
    let line: Vec<&'static str> = want.split(',').map(|x| *all.iter().find(|y| **y == x).unwrap_or_else(|| panic!("没有这派 AI：{x}，可选：{}", all.join(" ")))).collect();
    let save = get("--save", "");
    let map = Nation::load_war(&get("--map", "data/zhejiang.map")).expect("地图");
    let (next, out) = (Mutex::new(seeds.clone().into_iter()), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..get("--jobs", "4").parse().expect("线程数") {
            s.spawn(|| loop {
                let Some(seed) = next.lock().unwrap().next() else { return };
                let t = std::time::Instant::now();
                let dir = (!save.is_empty()).then(|| std::path::PathBuf::from(&save).join(format!("种子{seed}")));
                let g = play(&map, seed, days, &line, dir.as_deref(), |_| ()).expect("存复盘");
                let mut v: Vec<_> = Chronicle::by_school(&g).into_iter().collect();
                v.sort_by(|a, b| b.1.total_cmp(&a.1));
                println!("种子 {seed}：{:.1} 天 {:.0} 秒 {} | {}", g.world.tick as f64 / DAY, t.elapsed().as_secs_f64(), g.world.win_reason, v.iter().map(|(a, x)| format!("{a} {:.1}%", x * 100.0)).collect::<Vec<_>>().join("  "));
                out.lock().unwrap().push(g);
            });
        }
    });
    let mut v: Vec<_> = score(&out.into_inner().unwrap()).into_iter().collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    println!("== {} 局平均得分（1 = 平均水平）", seeds.len());
    for (a, x) in v {
        println!("{a:<12} {x:.2}  {}", brains::title(a));
    }
}
