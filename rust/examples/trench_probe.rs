//! 战壕朝向体检：每 8 小时看静止步兵脚下最深的那一面，对不对得上 2 格内真正贴着的敌人；圈里的阵地有没有朝里挖。
//! 用法：cargo run --release --example trench_probe -- [战役] [蓝 AI] [红 AI] [种子] [auto = 去掉 AI 的挖掘命令，全由引擎自动选]
use project571_rs::arena::{brain_by_id, fogged_world};
use project571_rs::engine::*;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let g = |i: usize, d: &str| a.get(i).cloned().unwrap_or_else(|| d.into());
    let seed: u64 = g(3, "0").parse().unwrap();
    let c = project571_rs::campaign::by_id(&g(0, "menglianggu")).unwrap();
    let mut w = World::new_campaign(c, 1000 + seed, 7 * seed + 3);
    w.ai_external = true;
    let (mut b, mut r) = (brain_by_id(&g(1, "ai-解围")).unwrap(), brain_by_id(&g(2, "ai-围歼")).unwrap());
    let target = match c.goal { project571_rs::campaign::Goal::Encircle { target, .. } => target, _ => "" };
    let auto = g(4, "") == "auto";
    let mut sum = [[0usize; 4]; 3];
    while w.winner.is_none() {
        if (w.tick - c.start_tick) % 16 == 0 {
            for u in w.units.iter().filter(|u| u.strength > 0.0 && u.kind == UnitKind::Infantry && u.path.is_empty() && u.entrench >= 16) {
                let (c, r) = axial_to_offset(u.pos);
                let k = (r * w.cols + c) as usize;
                let dug = w.tiles.dug(k);
                let s = &mut sum[if !target.is_empty() && u.id.starts_with(target) { 2 } else { (u.faction == Faction::Red) as usize }];
                for e in w.units.iter().filter(|e| e.faction != u.faction && e.strength > 0.0 && e.kind == UnitKind::Infantry && (1..=2).contains(&hex_distance(e.pos, u.pos))) {
                    let d = hex_dir_toward(u.pos, e.pos).unwrap();
                    s[0] += 1;
                    if trench_from(&dug, d) * 2 < trench_max(&dug) { s[1] += 1 }
                }
                s[2] += 1;
                s[3] += dug.iter().filter(|&&x| x * 2 >= trench_max(&dug)).count();
            }
        }
        let mut ob = b.plan(&mut fogged_world(&w, Faction::Blue, 11 + seed), Faction::Blue);
        let mut or = r.plan(&mut fogged_world(&w, Faction::Red, 29 + seed), Faction::Red);
        if auto {
            ob.retain(|o| o.dig.is_none());
            or.retain(|o| o.dig.is_none());
        }
        w.apply_orders(Faction::Blue, &ob);
        w.apply_orders(Faction::Red, &or);
        w.advance();
    }
    for (k, s) in sum.iter().enumerate() {
        println!("{} 贴近的敌人 {}，来袭那面工事不到最深一半的 {:.0}%；每格平均有 {:.1} 面挖得差不多深", ["蓝", "红", "被围"][k], s[0], 100.0 * s[1] as f64 / s[0].max(1) as f64, s[3] as f64 / s[2].max(1) as f64);
    }
    println!("{}", w.win_reason);
}
