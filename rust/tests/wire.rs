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
    while w.winner.is_none() && w.tick < 400 {
        w.advance();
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
            units: w.units.iter().filter(|u| u.strength > 0.0).map(|u| WatchUnit { id: u.id.clone(), name: u.name.clone(), faction: u.faction, kind: u.kind, pos: u.pos, strength: u.strength, next: u.path.first().copied(), path_len: u.path.len(), bombard_target: u.bombard_target, move_progress: u.move_progress, entrench: u.entrench, deployed: u.deployed() }).collect(),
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
        }
    }
}

#[test]
fn client_messages_roundtrip() {
    use project571_rs::wire::{decode_client, encode_client};
    let msgs = vec![
        ClientMsg::Hello { name: "甲".into(), side: Some(Faction::Red), room: Some("r1".into()), vs: Some("hard".into()), size: Some(250) },
        ClientMsg::Orders { tick: 7, think_us: 1234, orders: vec![Order { unit: "b-inf-001".into(), path: Some(vec![Axial { q: 1, r: -2 }, Axial { q: 2, r: -2 }]), ..Default::default() }, Order { unit: "b-art-01".into(), bombard: Some(Axial { q: -3, r: 4 }), ..Default::default() }, Order { unit: "x".into(), hold: true, ..Default::default() }] },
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
