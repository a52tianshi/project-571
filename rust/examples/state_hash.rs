//! 逐回合校验：每回合给全部部队、格子、战报算一个指纹，每 16 回合打印一行。改引擎前后输出必须逐字相同。
//! 用法：cargo run --release --example state_hash -- <flat|hills|战役 id> <蓝方 AI> <红方 AI> <种子> [最多回合] [平地每方连数]
use project571_rs::arena::{brain_by_id, fogged_world};
use project571_rs::engine::*;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let seed: u64 = a[3].parse().unwrap();
    let most: i32 = a.get(4).map_or(400, |v| v.parse().unwrap());
    let size: i32 = a.get(5).map_or(100, |v| v.parse().unwrap());
    let mut w = match project571_rs::campaign::by_id(&a[0]) {
        Some(c) => World::new_campaign(c, 1000 + seed, 7 * seed + 3),
        None => {
            let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, size, 1000 + seed, 7 * seed + 3);
            if a[0] == "hills" {
                w.raise_hills(seed);
            }
            w
        }
    };
    w.ai_external = true;
    let (mut b, mut r) = (brain_by_id(&a[1]).unwrap(), brain_by_id(&a[2]).unwrap());
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for k in 0..most {
        if w.winner.is_some() {
            break;
        }
        let ob = b.plan(&mut fogged_world(&w, Faction::Blue, 11 + seed), Faction::Blue);
        let or = r.plan(&mut fogged_world(&w, Faction::Red, 29 + seed), Faction::Red);
        let mut text = format!("{:?}{:?}", w.apply_orders(Faction::Blue, &ob), w.apply_orders(Faction::Red, &or));
        w.advance();
        for u in &w.units {
            text += &serde_json::to_string(u).unwrap();
        }
        for t in w.tiles.iter() {
            text.push(if t.controller == Faction::Blue { 'b' } else { 'r' });
            text += &trench_code(&t.dug).to_string();
        }
        text += &w.logs.join("|");
        for x in text.bytes() {
            h = (h ^ x as u64).wrapping_mul(0x100_0000_01b3);
        }
        if k % 16 == 15 {
            println!("{} {h:016x} {}", w.tick, w.units.len());
        }
    }
    println!("终 {} {h:016x} {}", w.tick, w.win_reason);
}
