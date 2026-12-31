//! 排查偏差来源：开局后把所有部队与格子归属左右镜像（蓝方到东边、红方到西边），再统计胜率。
use project571_rs::engine::*;

fn mirror(w: &mut World) {
    let cols = w.cols;
    for u in w.units.iter_mut() {
        let (c, r) = axial_to_offset(u.pos);
        u.pos = offset_to_axial(cols - 1 - c, r);
    }
    for k in 0..w.tiles.len() {
        w.tiles.set_controller(k, if (k as i32 % cols) < cols / 2 { Faction::Red } else { Faction::Blue });
    }
    w.rebuild_occupancy();
}

fn main() {
    let games: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(120);
    for d in [Doctrine::Spearhead, Doctrine::Spearhead] {
        for swapped in [false, true] {
            let (mut blue, mut red) = (0, 0);
            for seed in 0..games {
                let mut w = World::new_scaled_seeded(GameMode::Eve, d, d, 100, 1000 + seed, 7 * seed + 3);
                if swapped {
                    mirror(&mut w);
                }
                while w.winner.is_none() && w.tick < 600 {
                    w.advance();
                }
                match w.winner {
                    Some(Faction::Blue) => blue += 1,
                    Some(Faction::Red) => red += 1,
                    None => {}
                }
            }
            let (west, east) = if swapped { ("红", "蓝") } else { ("蓝", "红") };
            println!("{:>10?} {}：蓝胜 {:>3} 红胜 {:>3}（西边={} 东边={}）", d, if swapped { "左右对调" } else { "原布局" }, blue, red, west, east);
        }
    }
}
