//! 复盘：录下的增量帧存成文件再读回来，任意拖动进度都能还原出和直播时一样的画面；战报能生成。
use project571_rs::arena::*;
use project571_rs::engine::*;
use project571_rs::replay::{decode, encode, Player, Report, Tape};
use project571_rs::wire::{take_frame, ServerEncoder};

/// 跑一局（引擎内置 AI），每回合编码一帧观战画面；第 `reset_at` 回合时“重开新局”（回合倒退）。
fn record(reset_at: i32) -> (Tape, Vec<(i32, usize, usize)>, usize) {
    let mut enc = ServerEncoder::new();
    let mut tape = Tape::default();
    let mut truth = Vec::new(); // 每帧（回合、单位数、战报条数）
    let mut logs: Vec<String> = Vec::new();
    let mut pushed = 0;
    let mut w = World::new_scaled_seeded(GameMode::Eve, Doctrine::Spearhead, Doctrine::Counter, 30, 3, 9);
    for k in 0..260 {
        if k == reset_at {
            w = World::new_scaled_seeded(GameMode::Eve, Doctrine::Spearhead, Doctrine::Counter, 30, 5, 7);
            logs.clear();
            pushed = 0;
        }
        let before = w.tick;
        w.advance();
        if w.tick != before {
            // 打完以后回合不再前进，就不再加战报（每回合一条，好核对不丢不重）
            logs.insert(0, format!("[{}] 战报 {}", battle_clock(w.tick), w.tick));
            logs.truncate(40);
            pushed += 1;
        }
        let frame = WatchFrame {
            tick: w.tick,
            cols: w.cols,
            rows: w.rows,
            per_side: w.per_side,
            title: "复盘测试".into(),
            blue_name: "蓝".into(),
            red_name: "红".into(),
            winner: w.winner,
            win_reason: w.win_reason.clone(),
            units: w.units.iter().filter(|u| u.strength > 0.0).map(|u| WatchUnit { id: u.id.clone(), name: u.name.clone(), faction: u.faction, kind: u.kind, pos: u.pos, strength: u.strength, next: u.path.first().copied(), path_len: u.path.len(), bombard_target: u.bombard_target, move_progress: u.move_progress, entrench: u.entrench, deployed: u.deployed(), org: u.morale, routing: w.is_routing(&u.id), supply: u.supply }).collect(),
            tile_ctrl: w.tiles.iter().map(|t| if t.controller == Faction::Blue { 'b' } else { 'r' }).collect(),
            tile_trench: w.tiles.iter().map(|t| trench_code(&t.dug)).collect(),
            logs: logs.clone(),
            ..Default::default()
        };
        let mut bytes = enc.encode_frame(&frame);
        let body = take_frame(&mut bytes).unwrap().unwrap();
        tape.push(body, w.tick);
        truth.push((w.tick, frame.units.len(), frame.logs.len()));
    }
    (tape, truth, pushed)
}

#[test]
fn replay_file_roundtrip_and_seek() {
    let (tape, truth, _) = record(100);
    assert_eq!(tape.start, 100, "回合倒退处记为最近一局的开头");
    let file = encode(&tape.bodies, tape.start).unwrap();
    let raw: usize = tape.bodies.iter().map(|b| b.len()).sum();
    assert!(file.len() * 2 < raw, "压缩后 {} 字节，原始 {raw}", file.len());
    let (bodies, start) = decode(&file).unwrap();
    assert_eq!((bodies.len(), start), (tape.bodies.len(), tape.start));
    assert!(decode(b"not a replay").is_err());

    let mut p = Player::new(bodies, start);
    let check = |p: &Player, k: usize| {
        let f = p.frame().unwrap();
        let (tick, units, _) = truth[start + k];
        assert_eq!((f.tick, f.units.len()), (tick, units), "第 {k} 帧");
    };
    check(&p, 0);
    assert_eq!(p.frame().unwrap().tick, 1, "最近一局从第 1 回合放起");
    for k in [5, 150, 3, 159, 0, 77, 76, 64, 63, 128] {
        p.seek(k);
        check(&p, k);
    }
    p.seek(158);
    assert!(p.step());
    check(&p, 159);
    assert!(!p.step(), "最后一帧之后不能再前进");
    assert!(p.at_end());
}

#[test]
fn battle_report_has_result_strength_table_and_full_log() {
    let (tape, truth, pushed) = record(-1);
    let md = Report::build(&tape.bodies, tape.start).unwrap().markdown();
    assert!(md.starts_with("# 战报：复盘测试"));
    assert!(md.contains("## 兵力变化"));
    // 每回合一条战报，跨帧去重后一条不少（每帧只带最近 40 条）
    assert_eq!(md.matches("战报 ").count(), pushed, "全部 {pushed} 条战报都在且不重复");
    assert!(md.contains(&format!("战报 {}\n", truth[truth.len() - 1].0)));
}

#[test]
fn replay_header_and_old_v1_files() {
    let (tape, _, _) = record(-1);
    let file = encode(&tape.bodies, tape.start).unwrap();
    let dir = std::env::temp_dir().join(format!("p571-replay-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.p571");
    std::fs::write(&path, &file).unwrap();
    let m = project571_rs::replay::read_meta(&path).expect("v2 文件头");
    assert_eq!((m.title.as_str(), m.blue.as_str(), m.red.as_str(), m.frames), ("复盘测试", "蓝", "红", tape.bodies.len()));
    assert_eq!(m.protocol, PROTOCOL_VERSION);
    // 旧的 v1（未压缩）文件照样能读
    let mut v1 = b"P571REPLAY1\n".to_vec();
    v1.push(tape.start as u8);
    for b in &tape.bodies {
        let mut n = b.len() as u64;
        loop {
            let byte = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                v1.push(byte);
                break;
            }
            v1.push(byte | 0x80);
        }
        v1.extend_from_slice(b);
    }
    assert_eq!(decode(&v1).unwrap().0.len(), tape.bodies.len());
    // 新版本录的文件：明确报错，不乱放
    let newer = String::from_utf8_lossy(&file[..file.iter().skip(12).position(|&b| b == b'\n').unwrap() + 12]).replace(&format!("\"protocol\":{PROTOCOL_VERSION}"), "\"protocol\":999");
    let mut f2 = newer.into_bytes();
    f2.extend_from_slice(&file[file.iter().skip(12).position(|&b| b == b'\n').unwrap() + 12..]);
    assert!(decode(&f2).unwrap_err().to_string().contains("新版本"));
    let _ = std::fs::remove_dir_all(&dir);
}
