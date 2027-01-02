//! 多核测速：同一局用不同的核数各打一遍，报每回合多少毫秒，并核对结果是不是一样。用法见 docs/multicore-test.md。
//!
//! war_bench [--map china|zhejiang|three|地图文件|浙江+上海] [--days 2] [--threads 1,2,4,8] [--seed 1]
//!           [--write 存档]  打完存下来
//!           [--from 存档]   从存档接着打 --days 天，测后期用
use project571_rs::grand::{enlist, turn, Grand, DAY};
use project571_rs::nation::Nation;
use project571_rs::save;
use project571_rs::tape::{Camera, Writer};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;

/// 局面的指纹：每个连在哪、多少兵，每个县归谁。
fn mark(g: &Grand) -> u64 {
    let mut h = DefaultHasher::new();
    for u in &g.world.units {
        (&u.id, u.faction.0, u.pos.q, u.pos.r, u.strength.to_bits(), u.morale.to_bits(), u.supply.to_bits()).hash(&mut h);
    }
    g.sites.iter().for_each(|s| (s.owner.0, s.lord, s.pool.to_bits(), s.tax.to_bits()).hash(&mut h));
    h.finish()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let map = match get("--map").as_deref().unwrap_or("china") {
        "china" => "全国".to_string(),
        "zhejiang" => "data/zhejiang.map".into(),
        "three" => "data/three.map".into(),
        x => x.into(),
    };
    let days: f64 = get("--days").map_or(2.0, |x| x.parse().expect("--days 要数字"));
    let seed: u64 = get("--seed").map_or(1, |x| x.parse().expect("--seed 要整数"));
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let threads: Vec<usize> = get("--threads").map_or_else(
        || {
            let mut v: Vec<usize> = std::iter::successors(Some(1), |n| Some(n * 2)).take_while(|&n| n < cores).collect();
            v.push(cores);
            v
        },
        |x| x.split(',').map(|n| n.trim().parse().expect("--threads 要用逗号隔开的整数")).collect(),
    );
    let nation = match Nation::load_war(&map) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("读不了地图 {map}：{e}。要在仓库的 rust 目录里运行。");
            std::process::exit(1);
        }
    };
    let (from, write) = (get("--from"), get("--write"));
    println!("系统 {} {}，逻辑核 {cores}，地图 {map}，种子 {seed}，{days} 天", std::env::consts::OS, std::env::consts::ARCH);
    println!("| 线程 | 每回合毫秒 | AI | 引擎 | 抄录像 | 最慢一回合 | 倍数 | 指纹 |");
    println!("|---:|---:|---:|---:|---:|---:|---:|---|");
    let (mut base, mut marks) = (0.0, Vec::new());
    for n in threads {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(n).build().expect("开不了线程");
        let (ms, worst, print) = pool.install(|| {
            let (mut g, mut staff) = match &from {
                Some(f) => {
                    let game = save::read(f.as_ref(), &nation).expect("读不了存档");
                    (game.g, game.staff)
                }
                None => (Grand::new(&nation, seed), Vec::new()),
            };
            let (mut camera, end) = (Camera::default(), g.world.tick as f64 + days * DAY);
            let tape = Writer::new(std::io::sink()).unwrap();
            let (mut ms, mut worst, mut ticks) = ([0.0f64; 3], 0.0f64, 0);
            while g.world.winner.is_none() && (g.world.tick as f64) < if from.is_some() { end } else { days * DAY } {
                let t = Instant::now();
                enlist(&mut staff, &mut g);
                turn(&mut staff, &mut g);
                let a = t.elapsed().as_secs_f64();
                g.advance();
                let b = t.elapsed().as_secs_f64();
                tape.page(camera.snap(&mut g, false)).unwrap();
                staff.iter_mut().for_each(|s| s.log.clear());
                let c = t.elapsed().as_secs_f64();
                ms[0] += a * 1e3;
                ms[1] += (b - a) * 1e3;
                ms[2] += (c - b) * 1e3;
                worst = worst.max(c * 1e3);
                ticks += 1;
            }
            if let Some(f) = &write {
                let body = save::freeze(&g, &staff, &Default::default()).expect("存不了");
                save::write(f.as_ref(), &save::card(&g, None), &body).expect("写不了存档");
            }
            (ms.map(|x| x / ticks.max(1) as f64), worst, mark(&g))
        });
        let all: f64 = ms.iter().sum();
        if marks.is_empty() {
            base = all;
        }
        marks.push(print);
        println!("| {n} | {all:.1} | {:.1} | {:.1} | {:.1} | {worst:.0} | {:.2} | {print:016x} |", ms[0], ms[1], ms[2], base / all);
    }
    if marks.iter().all(|m| *m == marks[0]) {
        println!("各种线程数打出来的结果一样。");
    } else {
        println!("!! 结果不一样，这是程序的错，请把整段输出发回来。");
        std::process::exit(2);
    }
}
