//! 线格式（protobuf + 只发变化）：编码再解码后必须还原出完整局面；跳过若干回合（读得慢）也一样。

use project571_rs::arena::*;
use project571_rs::engine::*;
use project571_rs::wire::{take_frame, ServerDecoder, ServerEncoder};

fn round(x: f64) -> f64 {
    x as f32 as f64
}

fn same_obs(a: &Observation, b: &Observation) {
    assert_eq!(a.tick, b.tick);
    assert_eq!(a.units.len(), b.units.len(), "第 {} 回合单位数", a.tick);
    let mut x: Vec<&UnitView> = a.units.iter().collect();
    let mut y: Vec<&UnitView> = b.units.iter().collect();
    x.sort_by(|p, q| p.id.cmp(&q.id));
    y.sort_by(|p, q| p.id.cmp(&q.id));
    for (p, q) in x.iter().zip(&y) {
        assert_eq!(p.id, q.id);
        assert_eq!((p.faction, p.kind, p.pos, &p.path, p.bombard_target, p.move_progress, p.entrench), (q.faction, q.kind, q.pos, &q.path, q.bombard_target, q.move_progress, q.entrench), "{}", p.id);
        assert_eq!(round(p.strength), q.strength, "{}", p.id);
        assert_eq!((round(p.org), p.routing), (q.org, q.routing), "{} 组织度", p.id);
        assert_eq!(p.supply.map(round), q.supply, "{} 补给", p.id);
    }
    assert_eq!(a.events.len(), b.events.len());
    assert_eq!(a.rejected, b.rejected);
}

fn decode_one(dec: &mut ServerDecoder, mut bytes: Vec<u8>) -> ServerMsg {
    let f = take_frame(&mut bytes).unwrap().expect("一条完整消息");
    assert!(bytes.is_empty());
    dec.decode(&f).unwrap()
}

#[test]
fn observation_deltas_roundtrip_even_when_ticks_are_skipped() {
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Counter, 100, 3, 9);
    let (mut enc, mut dec) = (ServerEncoder::new(), ServerDecoder::new());
    let (mut full_bytes, mut delta_bytes) = (0usize, 0usize);
    let mut sent = 0;
    let mut mem = vec![0u64; w.tiles.len()];
    let mut dug_seen = 0;
    let mut routed_seen = false;
    while w.winner.is_none() && w.tick < 400 {
        w.advance();
        if w.tick == 50 {
            // 保证测到非满组织度和溃退状态
            let u = w.units.iter_mut().find(|u| u.faction == Faction::Blue).unwrap();
            u.morale = 2.0; // 低于归队门槛 6，保证下一份局面里还在溃退
            u.supply = 33.3; // 保证测到不满的补给
            let id = u.id.clone();
            w.routing.insert(id);
        }
        // 模拟读得慢：每 7 回合里跳过 3 回合
        if w.tick % 7 < 3 {
            continue;
        }
        let obs = observe(&w, Faction::Blue, vec![format!("测试 {}", w.tick)]);
        let bytes = enc.encode_observe(&obs);
        delta_bytes += bytes.len();
        full_bytes += ServerEncoder::new().encode_observe(&obs).len();
        match decode_one(&mut dec, bytes) {
            ServerMsg::Observe(got) => {
                same_obs(&obs, &got);
                routed_seen |= got.units.iter().any(|u| u.routing && u.org < org_max(u.kind));
                // 工事：视野内的实时更新，视野外保持上次看到的
                for (m, &c) in mem.iter_mut().zip(&obs.trench) {
                    if c != TRENCH_UNKNOWN {
                        *m = c;
                    }
                }
                for (i, &m) in mem.iter().enumerate() {
                    assert_eq!(got.trench.get(i).copied().unwrap_or(0), m, "第 {} 回合格子 {i} 工事", w.tick);
                }
                dug_seen = dug_seen.max(mem.iter().filter(|&&m| m != 0).count());
            }
            other => panic!("{other:?}"),
        }
        sent += 1;
    }
    assert!(sent > 100);
    assert!(routed_seen, "应该传过溃退中、组织度不满的连");
    assert!(dug_seen > 0, "应该看到过工事");
    // 只发变化应明显更小
    assert!(delta_bytes * 3 < full_bytes, "增量 {delta_bytes} 字节，全量 {full_bytes} 字节");
}

#[test]
fn watch_frame_deltas_roundtrip() {
    let mut w = World::new_scaled_seeded(GameMode::Ext, Doctrine::Spearhead, Doctrine::Attrition, 50, 5, 11);
    let (mut enc, mut dec) = (ServerEncoder::new(), ServerDecoder::new());
    let mut logs: Vec<String> = Vec::new();
    while w.winner.is_none() && w.tick < 300 {
        w.advance();
        if w.tick % 5 == 0 {
            continue;
        }
        logs.insert(0, format!("战报 {}", w.tick));
        logs.truncate(40);
        let frame = WatchFrame {
            tick: w.tick,
            cols: w.cols,
            rows: w.rows,
            per_side: w.per_side,
            title: "测试".into(),
            blue_name: "蓝".into(),
            red_name: if w.tick > 100 { "红（换人）".into() } else { "红".into() },
            winner: w.winner,
            units: w.units.iter().filter(|u| u.strength > 0.0).map(|u| WatchUnit { id: u.id.clone(), name: u.name.clone(), faction: u.faction, kind: u.kind, pos: u.pos, strength: u.strength, next: u.path.first().copied(), path_len: u.path.len(), bombard_target: u.bombard_target, move_progress: u.move_progress, entrench: u.entrench, deployed: u.deployed(), org: u.morale, routing: w.is_routing(&u.id), supply: u.supply }).collect(),
            tile_ctrl: w.tiles.iter().map(|t| if t.controller == Faction::Blue { 'b' } else { 'r' }).collect(),
            tile_trench: w.tiles.iter().map(|t| trench_code(&t.dug)).collect(),
            logs: logs.clone(),
            error: (w.tick % 50 < 10).then(|| "提示".to_string()),
            ..Default::default()
        };
        let got = match decode_one(&mut dec, enc.encode_frame(&frame)) {
            ServerMsg::Frame(f) => f,
            other => panic!("{other:?}"),
        };
        assert_eq!(got.tile_ctrl, frame.tile_ctrl, "第 {} 回合地图归属", w.tick);
        assert_eq!(got.tile_trench, frame.tile_trench, "第 {} 回合工事", w.tick);
        assert_eq!(got.logs, frame.logs);
        assert_eq!((got.red_name.as_str(), &got.error), (frame.red_name.as_str(), &frame.error));
        assert_eq!(got.units.len(), frame.units.len());
        let mut a = frame.units.clone();
        let mut b = got.units.clone();
        a.sort_by(|p, q| p.id.cmp(&q.id));
        b.sort_by(|p, q| p.id.cmp(&q.id));
        for (p, q) in a.iter().zip(&b) {
            assert_eq!((&p.id, &p.name, p.pos, p.next, p.path_len, p.bombard_target, p.move_progress, p.entrench), (&q.id, &q.name, q.pos, q.next, q.path_len, q.bombard_target, q.move_progress, q.entrench));
            assert_eq!(round(p.strength), q.strength);
            assert_eq!((round(p.org), p.routing), (q.org, q.routing), "{} 组织度", p.id);
            assert_eq!((round(p.supply), p.kind), (q.supply, q.kind), "{} 补给/兵种", p.id);
        }
    }
}

#[test]
fn client_messages_roundtrip() {
    use project571_rs::wire::{decode_client, encode_client};
    let msgs = vec![
        ClientMsg::Hello { name: "甲".into(), side: Some(Faction::Red), room: Some("r1".into()), vs: Some("encircle".into()), size: Some(250) },
        ClientMsg::Orders { tick: 7, think_us: 1234, orders: vec![Order { unit: "b-inf-001".into(), path: Some(vec![Axial { q: 1, r: -2 }, Axial { q: 2, r: -2 }]), ..Default::default() }, Order { unit: "b-art-01".into(), bombard: Some(Axial { q: -3, r: 4 }), ..Default::default() }, Order { unit: "x".into(), hold: true, dig: Some(0), ..Default::default() }, Order { unit: "y".into(), dig: Some(-1), ..Default::default() }, Order { unit: "t".into(), deliver: Some("b-inf-001".into()), ..Default::default() }, Order { unit: "t2".into(), deliver: Some(String::new()), ..Default::default() }] },
        ClientMsg::Control { cmd: Control::Speed { tick_ms: 33 } },
        ClientMsg::SetSeat { room: "r".into(), key: "k".into(), side: Faction::Blue, ai: None },
    ];
    for m in msgs {
        let mut bytes = encode_client(&m);
        let f = take_frame(&mut bytes).unwrap().unwrap();
        let back = decode_client(&f).unwrap();
        assert_eq!(format!("{m:?}"), format!("{back:?}"));
    }
}

/// 旧录像（协议 2）里没有组织度字段：读出来按满组织度、不在溃退。满组织度的连编码时也不发这个字段，等同旧格式。
#[test]
fn old_frame_without_org_defaults_full() {
    let u = WatchUnit { id: "u".into(), name: "u".into(), faction: Faction::Blue, kind: UnitKind::Infantry, pos: Axial::default(), strength: 100.0, next: None, path_len: 0, bombard_target: None, move_progress: 0, entrench: 0, deployed: false, org: INFANTRY.max_morale, routing: false, supply: INFANTRY.max_supply };
    let frame = WatchFrame { tick: 1, cols: 4, rows: 4, units: vec![u], ..Default::default() };
    let bytes = ServerEncoder::new().encode_frame(&frame);
    let full = {
        let mut v = frame.clone();
        v.units[0].org = 7.5;
        ServerEncoder::new().encode_frame(&v).len()
    };
    assert!(bytes.len() < full, "满组织度不应下发 org 字段");
    match decode_one(&mut ServerDecoder::new(), bytes) {
        ServerMsg::Frame(f) => assert_eq!((f.units[0].org, f.units[0].routing), (INFANTRY.max_morale, false)),
        other => panic!("{other:?}"),
    }
}

fn unit_of(id: &str, faction: Faction, kind: UnitKind, pos: Axial) -> Unit {
    let t = tpl(kind);
    Unit { id: id.into(), name: id.into(), faction, kind, pos, strength: t.max_strength, morale: t.max_morale, supply: t.max_supply, path: vec![], bombard_target: None, move_progress: 0, move_required: 0, attack_penalty: 1.0, entrench: 0, dug_ticks: 0, still: 0 }
}

/// 敌军补给只在侦察距离（2 格）内可见；更远的（仍在 10 格视野内）看得到单位、看不到补给，还原时按满补给
#[test]
fn enemy_supply_only_within_scout_range() {
    let mut w = World::new_battle(GameMode::Ext, Doctrine::Spearhead, Doctrine::Spearhead);
    w.units = vec![
        unit_of("b", Faction::Blue, UnitKind::Infantry, offset_to_axial(40, 30)),
        unit_of("ra", Faction::Red, UnitKind::Infantry, offset_to_axial(42, 30)),
        unit_of("rb", Faction::Red, UnitKind::Infantry, offset_to_axial(46, 30)),
    ];
    for u in w.units.iter_mut().filter(|u| u.faction == Faction::Red) {
        u.supply = 10.0;
    }
    let obs = observe(&w, Faction::Blue, Vec::new());
    let sup = |id: &str| obs.units.iter().find(|u| u.id == id).unwrap().supply;
    assert_eq!(sup("b"), Some(100.0));
    assert_eq!(sup("ra"), Some(10.0));
    assert_eq!(sup("rb"), None);
    let local = world_from_observation(&obs, &w.terrain, w.per_side, 1);
    assert_eq!(local.units.iter().find(|u| u.id == "rb").unwrap().supply, 100.0);
    // 过线以后也一样
    let got = match decode_one(&mut ServerDecoder::new(), ServerEncoder::new().encode_observe(&obs)) {
        ServerMsg::Observe(o) => o,
        other => panic!("{other:?}"),
    };
    same_obs(&obs, &got);
}
