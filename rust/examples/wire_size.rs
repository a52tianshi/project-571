//! 线格式体积实测：同一局对战逐回合比较 JSON 全量、protobuf 全量、protobuf 只发变化。
//! 用法：cargo run --release --example wire_size -- [每方连数=100]
use project571_rs::arena::*;
use project571_rs::engine::*;
use project571_rs::wire::ServerEncoder;

fn main() {
    let n: i32 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(100);
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead, n, 7, 3);
    w.ai_external = true;
    let (mut blue, mut red) = (brain_by_id("encircle").unwrap(), brain_by_id("counter").unwrap());
    let (mut enc_obs, mut enc_frame) = (ServerEncoder::new(), ServerEncoder::new());
    let (mut j_obs, mut p_obs, mut d_obs, mut j_fr, mut p_fr, mut d_fr, mut ticks) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let mut logs: Vec<String> = Vec::new();
    while w.winner.is_none() && w.tick < 1500 {
        let ob = blue.plan(&mut fogged_world(&w, Faction::Blue, 11), Faction::Blue);
        let or = red.plan(&mut fogged_world(&w, Faction::Red, 29), Faction::Red);
        w.apply_orders(Faction::Blue, &ob);
        w.apply_orders(Faction::Red, &or);
        w.advance();
        let obs = observe(&w, Faction::Blue, vec![]);
        j_obs += serde_json::to_vec(&ServerMsg::Observe(obs.clone())).unwrap().len() + 1;
        p_obs += ServerEncoder::new().encode_observe(&obs).len();
        d_obs += enc_obs.encode_observe(&obs).len();
        logs.splice(0..0, w.logs.iter().take(3).cloned());
        logs.truncate(40);
        let frame = WatchFrame {
            tick: w.tick, cols: w.cols, rows: w.rows, per_side: w.per_side, title: w.scenario_title.clone(),
            blue_name: "蓝".into(), red_name: "红".into(), winner: w.winner, blue_lost: w.blue_lost, red_destroyed: w.red_destroyed,
            units: w.units.iter().filter(|u| u.strength > 0.0).map(|u| WatchUnit { id: u.id.clone(), name: u.name.clone(), faction: u.faction, kind: u.kind, pos: u.pos, strength: u.strength, next: u.path.first().copied(), path_len: u.path.len(), bombard_target: u.bombard_target, move_progress: u.move_progress, entrench: u.entrench, deployed: u.deployed(), org: u.morale, routing: w.is_routing(&u.id), supply: u.supply }).collect(),
            tile_ctrl: w.tiles.iter().map(|t| if t.controller == Faction::Blue { 'b' } else { 'r' }).collect(),
            events: w.events.iter().map(|e| EventView { kind: e.kind.to_string(), at: e.at, from: e.from.clone(), summary: e.summary.clone(), destroyed: e.destroyed }).collect(),
            logs: w.logs.iter().take(40).cloned().collect(),
            ..Default::default()
        };
        j_fr += serde_json::to_vec(&ServerMsg::Frame(frame.clone())).unwrap().len() + 1;
        p_fr += ServerEncoder::new().encode_frame(&frame).len();
        d_fr += enc_frame.encode_frame(&frame).len();
        ticks += 1;
    }
    let kb = |x: usize| x as f64 / ticks as f64 / 1024.0;
    println!("每方 {n} 连，共 {ticks} 回合，平均每回合：");
    println!("  指挥官局面  JSON 全量 {:6.2} KB | protobuf 全量 {:6.2} KB | protobuf 只发变化 {:6.2} KB（是 JSON 的 {:.0}%）", kb(j_obs), kb(p_obs), kb(d_obs), 100.0 * d_obs as f64 / j_obs as f64);
    println!("  观战画面    JSON 全量 {:6.2} KB | protobuf 全量 {:6.2} KB | protobuf 只发变化 {:6.2} KB（是 JSON 的 {:.0}%）", kb(j_fr), kb(p_fr), kb(d_fr), 100.0 * d_fr as f64 / j_fr as f64);
    println!("  按每回合 200 ms：指挥官 {:.1} → {:.1} KB/s，观众 {:.1} → {:.1} KB/s", kb(j_obs) * 5.0, kb(d_obs) * 5.0, kb(j_fr) * 5.0, kb(d_fr) * 5.0);
}
