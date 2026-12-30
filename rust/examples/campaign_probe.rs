//! 战役测算：各家 AI 打战役的双方，看按时破城的比例和破城时刻。
//! 用法：cargo run --release --example campaign_probe -- [--id wenzhou1941] [--blue a,b] [--red a,b] [--games 每组局数，默认 4] [--seed0 N] [--blue-attack 倍数] [--red-attack 倍数] [--n 批次=连数,批次=连数（只能减）]
use project571_rs::arena::{brain_by_id, fogged_world};
use project571_rs::engine::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let all = "ai-指挥链,ai-炮台,ai-gemini,ai-gpt,ai-claude,ai-hermes,encircle,recon,counter,spearhead,dispersed,attrition";
    let list = |k: &str| -> Vec<String> { get(k).unwrap_or_else(|| all.into()).split(',').map(String::from).collect() };
    let (blue, red) = (list("--blue"), list("--red"));
    let games: usize = get("--games").and_then(|v| v.parse().ok()).unwrap_or(4);
    let seed0: u64 = get("--seed0").and_then(|v| v.parse().ok()).unwrap_or(0);
    let cut: Vec<(String, usize)> = get("--n").map_or(Vec::new(), |v| v.split(',').map(|x| x.split_once('=').map(|(a, b)| (a.to_string(), b.parse().unwrap())).unwrap()).collect());
    let c = project571_rs::campaign::by_id(&get("--id").unwrap_or_else(|| "wenzhou1941".into())).expect("没有这个战役");
    let jobs: Vec<(usize, usize, u64)> = (0..games as u64).flat_map(|s| (0..blue.len()).flat_map(move |b| (0..list("--red").len()).map(move |r| (b, r, s)))).collect();
    let mul: [Option<f64>; 2] = [get("--blue-attack"), get("--red-attack")].map(|v| v.and_then(|v| v.parse().ok()));
    // 双方战斗部队的总人数（兵力 100 = 150 人，炮兵一个连 100 人），用来算战损
    let men = |w: &World, f: Faction| -> f64 { w.units.iter().chain(w.pending.iter().map(|(_, u)| u)).filter(|u| u.faction == f && is_combat(u.kind)).map(|u| u.strength.max(0.0) * if u.kind == UnitKind::Artillery { 5.0 } else { 1.5 }).sum() };
    // 攻方：温州是蓝方破城，孟良崮是红方围歼
    let siege = c.goal == project571_rs::campaign::Goal::City;
    let dead = Mutex::new([0.0f64; 2]);
    let next = AtomicUsize::new(0);
    // (蓝, 红, 破城回合, 蓝剩, 红剩, 理由)
    let out: Mutex<Vec<(usize, usize, Option<i32>, usize, usize)>> = Mutex::new(Vec::new());
    std::thread::scope(|sc| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            sc.spawn(|| {
                while let Some(&(bi, ri, s)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let seed = seed0 + s;
                    let mut w = World::new_campaign(c, 1000 + seed, 7 * seed + 3);
                    w.ai_external = true;
                    for (k, m) in mul.iter().enumerate() {
                        w.attack_mul[k] = m.unwrap_or(w.attack_mul[k]);
                    }
                    let keep = |id: &str| !cut.iter().any(|(g, n)| id[..id.len() - 2] == *g && id[id.len() - 2..].parse::<usize>().unwrap() > *n);
                    if !cut.is_empty() {
                        w.units.retain(|u| keep(&u.id));
                        w.pending.retain(|(_, u)| keep(&u.id));
                        w.rebuild_occupancy();
                    }
                    let had = [men(&w, Faction::Blue), men(&w, Faction::Red)];
                    let (mut b, mut r) = (brain_by_id(&blue[bi]).unwrap(), brain_by_id(&red[ri]).unwrap());
                    while w.winner.is_none() {
                        let ob = b.plan(&mut fogged_world(&w, Faction::Blue, 11 + seed), Faction::Blue);
                        let or = r.plan(&mut fogged_world(&w, Faction::Red, 29 + seed), Faction::Red);
                        w.apply_orders(Faction::Blue, &ob);
                        w.apply_orders(Faction::Red, &or);
                        w.advance();
                    }
                    let mut d = dead.lock().unwrap();
                    d[0] += had[0] - men(&w, Faction::Blue);
                    d[1] += had[1] - men(&w, Faction::Red);
                    drop(d);
                    let left = |f: Faction| w.units.iter().filter(|u| u.faction == f && is_combat(u.kind)).count();
                    let fall = (w.winner == Some(if siege { Faction::Blue } else { Faction::Red })).then_some(w.tick);
                    out.lock().unwrap().push((bi, ri, fall, left(Faction::Blue), left(Faction::Red)));
                }
            });
        }
    });
    let out = out.into_inner().unwrap();
    let [bn, rn] = c.side_names;
    let win = if siege { "按时破城" } else { "按时吃掉" };
    let show = |name: &str, v: Vec<&(usize, usize, Option<i32>, usize, usize)>| {
        let n = v.len().max(1);
        let mut t: Vec<i32> = v.iter().filter_map(|x| x.2).collect();
        t.sort();
        println!(
            "{name:<14} {n:>4} 局  {win} {:>3.0}%  时刻中位 {}  剩余 {bn} {:.1} / {rn} {:.1}",
            100.0 * t.len() as f64 / n as f64,
            t.get(t.len() / 2).map_or("—".into(), |&x| c.clock(x)),
            v.iter().map(|x| x.3).sum::<usize>() as f64 / n as f64,
            v.iter().map(|x| x.4).sum::<usize>() as f64 / n as f64
        );
    };
    println!("== 打{bn}（对全部对手）");
    for (i, b) in blue.iter().enumerate() { show(b, out.iter().filter(|x| x.0 == i).collect()); }
    println!("== 打{rn}（对全部对手）");
    for (i, r) in red.iter().enumerate() { show(r, out.iter().filter(|x| x.1 == i).collect()); }
    show("合计", out.iter().collect());
    let d = dead.into_inner().unwrap().map(|x| x / out.len().max(1) as f64);
    println!("平均战损（人） {bn} {:.0} / {rn} {:.0}  {rn}是{bn}的 {:.1} 倍", d[0], d[1], d[1] / d[0].max(1.0));
}
