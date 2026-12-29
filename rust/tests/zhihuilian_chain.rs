//! ai-指挥链 的指挥链不许越级：跑几局，编制表（chain.rs）不应拒绝过任何一次越级操作
//! （不合规的调动 / 下 Policy / 入编）。给别人的连下命令在类型上就做不到，这里核查剩下的运行时规则。
use project571_rs::arena::{brain_by_id, fogged_world, Brain};
use project571_rs::engine::*;

fn refused_in(foe: &str, side: Faction, ticks: i32) -> u64 {
    let me = "ai-指挥链";
    let (bn, rn) = if side == Faction::Blue { (me, foe) } else { (foe, me) };
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1001, 10);
    w.ai_external = true;
    let mut b = brain_by_id(bn).unwrap();
    let mut r = brain_by_id(rn).unwrap();
    while w.winner.is_none() && w.tick < ticks {
        let ob = b.plan(&mut fogged_world(&w, Faction::Blue, 11), Faction::Blue);
        let or = r.plan(&mut fogged_world(&w, Faction::Red, 29), Faction::Red);
        w.apply_orders(Faction::Blue, &ob);
        w.apply_orders(Faction::Red, &or);
        w.advance();
    }
    let mine = if side == Faction::Blue { &b } else { &r };
    match mine {
        Brain::AiZhihuilian(ai) => ai.chain_refused(),
        _ => panic!("不是 ai-指挥链"),
    }
}

#[test]
fn chain_never_skips_levels() {
    for (foe, side) in [("ai-claude", Faction::Blue), ("spearhead", Faction::Red), ("encircle", Faction::Blue)] {
        assert_eq!(refused_in(foe, side, 700), 0, "对 {foe} 时编制表拒绝了越级操作");
    }
}

/// 骑兵单独编成师直属的骑兵营，不再拆进守哨位的步兵营
#[test]
fn cavalry_has_its_own_battalion() {
    for side in [Faction::Blue, Faction::Red] {
        let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, 100, 1001, 10);
        w.ai_external = true;
        let mut b = brain_by_id("ai-指挥链").unwrap();
        b.plan(&mut fogged_world(&w, side, 3), side);
        let text = b.chain(&w).unwrap();
        for line in text.lines().filter(|l| l.contains("｜连:") && !l.trim_start().starts_with("师 ")) {
            let n = line.matches("-cav-").count();
            assert_eq!(n, if line.contains("骑兵营") { 4 } else { 0 }, "{side:?}: {line}");
        }
    }
}
