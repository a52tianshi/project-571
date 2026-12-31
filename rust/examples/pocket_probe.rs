//! 孟良崮：被围部队每 4 小时的状况（连数、兵力、补给、工事、溃退、敌我在阵地附近的兵力）。
//! 用法：cargo run --release --example pocket_probe -- [国军 AI] [解放军 AI] [种子] [国军伤害倍数] [解放军伤害倍数] [主攻第2、3师晚到几小时，如 24,44]
use project571_rs::arena::{brain_by_id, fogged_world};
use project571_rs::engine::*;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let haul_auto = std::env::var("HAUL").is_ok_and(|v| v == "auto");
    let g = |i: usize, d: &str| a.get(i).cloned().unwrap_or_else(|| d.into());
    let seed: u64 = g(2, "0").parse().unwrap();
    let c = project571_rs::campaign::by_id("menglianggu").unwrap();
    let mut w = World::new_campaign(c, 1000 + seed, 7 * seed + 3);
    w.ai_external = true;
    if a.len() > 3 { w.attack_mul[0] = g(3, "1.0").parse().unwrap(); }
    w.attack_mul[1] = g(4, "1.0").parse().unwrap();
    // 试验：主攻纵队的第 2、3 师晚到几小时（1 纵 3 师要挡 65 师，不推迟）
    let late: Vec<i32> = g(5, "0,0").split(',').map(|x| x.parse().unwrap()).collect();
    if late.iter().any(|&h| h > 0) {
        let wave = |id: &str| -> i32 {
            let main = ["r04-", "r09-", "r01-", "r08-", "r06-"].iter().any(|p| id.starts_with(p));
            match id.as_bytes().get(4) {
                Some(b'2') if main => late[0],
                Some(b'3') if main && !id.starts_with("r01-") => late[1],
                _ => 0,
            }
        };
        let (now, then): (Vec<Unit>, Vec<Unit>) = w.units.drain(..).partition(|u| wave(&u.id) == 0);
        w.units = now;
        w.pending.extend(then.into_iter().map(|u| (c.start_tick + wave(&u.id) * 16, u)));
        w.pending.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.id.cmp(&b.1.id)));
        w.rebuild_occupancy();
    }
    let (mut b, mut r) = (brain_by_id(&g(0, "ai-解围")).unwrap(), brain_by_id(&g(1, "ai-gpt")).unwrap());
    let hq = w.terrain.hq(Faction::Blue);
    // [74 师, 援军] 贴近敌人（3 格内）的连次、其中补给不到一半的
    let mut thin = [[0usize; 2]; 2];
    while w.winner.is_none() {
        if (w.tick - c.start_tick) % 16 == 0 {
            let foes: Vec<Axial> = w.units.iter().filter(|u| u.faction == Faction::Red && is_combat(u.kind)).map(|u| u.pos).collect();
            for u in w.units.iter().filter(|u| u.faction == Faction::Blue && is_combat(u.kind) && foes.iter().any(|&f| hex_distance(f, u.pos) <= 3)) {
                let k = !u.id.starts_with("b74-") as usize;
                thin[k][0] += 1;
                thin[k][1] += (u.supply < tpl(u.kind).max_supply * SUPPLY_FULL_ATTACK) as usize;
            }
        }
        if (w.tick - c.start_tick) % 64 == 0 {
            let v: Vec<&Unit> = w.units.iter().filter(|u| u.id.starts_with("b74-") && u.kind == UnitKind::Infantry).collect();
            let n = v.len().max(1) as f64;
            let avg = |f: &dyn Fn(&Unit) -> f64| v.iter().map(|u| f(u)).sum::<f64>() / n;
            let red: f64 = w.units.iter().filter(|u| u.faction == Faction::Red && is_combat(u.kind) && hex_distance(u.pos, hq) <= 14).map(|u| u.strength).sum();
            println!(
                "{} 74师 {:>3} 连 兵力均 {:>3.0} 补给均 {:>3.0} 工事均 {:>3.0} 溃退 {:>2} 投降累计 {:?} | 14格内解放军兵力 {:>6.0} | 援军 {:>3} 连，最近 {} 格 | 断联 {}",
                c.clock(w.tick), v.len(), avg(&|u| u.strength), avg(&|u| u.supply), avg(&|u| u.entrench as f64),
                v.iter().filter(|u| w.is_routing(&u.id)).count(), w.surrendered, red,
                w.units.iter().filter(|u| u.faction == Faction::Blue && !u.id.starts_with("b74-") && is_combat(u.kind)).count(),
                w.units.iter().filter(|u| u.faction == Faction::Blue && !u.id.starts_with("b74-") && is_combat(u.kind)).map(|u| hex_distance(u.pos, hq)).min().unwrap_or(-1), w.cut
            );
        }
        let mut ob = b.plan(&mut fogged_world(&w, Faction::Blue, 11 + seed), Faction::Blue);
        let or = r.plan(&mut fogged_world(&w, Faction::Red, 29 + seed), Faction::Red);
        // 环境变量 HAUL=auto：去掉 AI 给运输队的命令，全由引擎自动送
        if haul_auto {
            ob.retain(|o| !o.unit.contains("-trn-"));
        }
        w.apply_orders(Faction::Blue, &ob);
        w.apply_orders(Faction::Red, &or);
        w.advance();
    }
    println!("前线缺补给：74师 {}/{} 援军 {}/{} 国军运输队损失 {}", thin[0][1], thin[0][0], thin[1][1], thin[1][0], w.transports_lost[0]);
    println!("{}", w.win_reason);
}
