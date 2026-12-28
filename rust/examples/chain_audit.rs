//! 指挥链越级核查：ai-指挥链 对给定对手各打 3 个种子 × 两边，统计编制表拒绝了多少次越级操作
//!（不合规的调动 / 下 Policy / 入编；指挥权机制下给别人的连下命令根本做不到）。应当永远是 0。
//! 用法：cargo run --release --example chain_audit -- ai-claude ai-gpt ...
use project571_rs::arena::{brain_by_id, fogged_world, Brain};
use project571_rs::engine::*;
fn main() {
    let foes: Vec<String> = std::env::args().skip(1).collect();
    let me = "ai-指挥链";
    let mut refused = 0u64;
    let mut ticks = 0u64;
    for foe in &foes {
        for seed in 0..3u64 {
            for side in [Faction::Blue, Faction::Red] {
                let (bn, rn) = if side == Faction::Blue { (me, foe.as_str()) } else { (foe.as_str(), me) };
                let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1000 + seed, 7 * seed + 3);
                w.ai_external = true;
                let mut b = brain_by_id(bn).unwrap();
                let mut r = brain_by_id(rn).unwrap();
                while w.winner.is_none() && w.tick < 3000 {
                    let ob = b.plan(&mut fogged_world(&w, Faction::Blue, 11 + seed), Faction::Blue);
                    let or = r.plan(&mut fogged_world(&w, Faction::Red, 29 + seed), Faction::Red);
                    w.apply_orders(Faction::Blue, &ob);
                    w.apply_orders(Faction::Red, &or);
                    w.advance();
                }
                ticks += w.tick as u64;
                let mine = if side == Faction::Blue { &b } else { &r };
                if let Brain::AiZhihuilian(ai) = mine {
                    refused += ai.chain_refused();
                }
            }
        }
    }
    println!("共 {} 局，{} 回合，编制表拒绝的越级操作 {} 次", foes.len() * 6, ticks, refused);
}
