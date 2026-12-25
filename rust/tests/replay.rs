//! 复盘：录下的增量帧存成文件再读回来，任意拖动进度都能还原出和直播时一样的画面；战报能生成。
use project571_rs::arena::*;
use project571_rs::engine::*;
use project571_rs::replay::{decode, encode, Player, Report, Tape};
use project571_rs::wire::{take_frame, ServerEncoder};

/// 跑一局（引擎内置 AI），每回合编码一帧观战画面；第 `reset_at` 回合时“重开新局”（回合倒退）。
fn record(reset_at: i32) -> (Tape, Vec<(i32, usize, usize)>) {
    let mut enc = ServerEncoder::new();
    let mut tape = Tape::default();
    let mut truth = Vec::new(); // 每帧（回合、单位数、战报条数）
    let mut logs: Vec<String> = Vec::new();
    let mut w = World::new_scaled_seeded(GameMode::Eve, Doctrine::Spearhead, Doctrine::Counter, 30, 3, 9);
    for k in 0..260 {
        if k == reset_at {
            w = World::new_scaled_seeded(GameMode::Eve, Doctrine::Balanced, Doctrine::Counter, 30, 5, 7);
            logs.clear();
        }
        w.advance();
        logs.insert(0, format!("[{}] 战报 {}", battle_clock(w.tick), w.tick));
        logs.truncate(40);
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
            units: w.units.iter().filter(|u| u.strength > 0.0).map(|u| WatchUnit { id: u.id.clone(), name: u.name.clone(), faction: u.faction, kind: u.kind, pos: u.pos, strength: u.strength, next: u.path.first().copied(), path_len: u.path.len(), bombard_target: u.bombard_target, move_progress: u.move_progress, entrench: u.entrench, deployed: u.deployed() }).collect(),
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
    (tape, truth)
}

#[test]
fn replay_file_roundtrip_and_seek() {
    let (tape, truth) = record(100);
    assert_eq!(tape.start, 100, "回合倒退处记为最近一局的开头");
    let file = encode(&tape.bodies, tape.start);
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
    let (tape, truth) = record(-1);
    let md = Report::build(&tape.bodies, tape.start).unwrap().markdown();
    assert!(md.starts_with("# 战报：复盘测试"));
    assert!(md.contains("## 兵力变化"));
    // 每回合一条战报，跨帧去重后一条不少（每帧只带最近 40 条）
    let n = truth.len();
    assert_eq!(md.matches("战报 ").count(), n, "全部 {n} 条战报都在且不重复");
    assert!(md.contains(&format!("战报 {}\n", truth[n - 1].0)));
}
