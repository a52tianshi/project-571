//! 与 Go 版逐回合比对：同一随机种子下，部队位置/兵力/路径/日志/战斗事件必须完全一致。
//! 基准文件由 `backend` 里的 `TestDumpGolden`（GOARCH=amd64，避免 FMA 融合）生成。

use project571_rs::engine::*;
use serde_json::Value;

fn doctrine(s: &str) -> Doctrine {
    Doctrine::parse(s).expect("doctrine")
}

fn axial(v: &Value) -> Axial {
    Axial { q: v["q"].as_i64().unwrap() as i32, r: v["r"].as_i64().unwrap() as i32 }
}

#[test]
fn rust_engine_matches_go_golden() {
    let default_path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/go_amd64.json").to_string();
    let path = std::env::var("P571_GOLDEN_FILE").unwrap_or(default_path);
    let data = std::fs::read_to_string(&path).expect("golden file");
    let cases: Vec<Value> = serde_json::from_str(&data).unwrap();
    assert!(!cases.is_empty());

    for (ci, case) in cases.iter().enumerate() {
        let n = case["n"].as_i64().unwrap() as i32;
        let (b, r) = (doctrine(case["blue"].as_str().unwrap()), doctrine(case["red"].as_str().unwrap()));
        let (s1, s2) = (case["s1"].as_u64().unwrap(), case["s2"].as_u64().unwrap());
        let mut w = World::new_scaled_seeded(GameMode::Eve, b, r, n, s1, s2);
        let tag = format!("case#{ci} n={n} {b:?} vs {r:?} seed=({s1},{s2})");

        for cp in case["checkpoints"].as_array().unwrap() {
            let want_tick = cp["tick"].as_i64().unwrap() as i32;
            while w.tick < want_tick && w.winner.is_none() {
                w.advance();
            }
            let st = w.snapshot();
            assert_eq!(st.tick, want_tick, "{tag}: tick");
            assert_eq!(st.blue_lost as i64, cp["blue_lost"].as_i64().unwrap(), "{tag} t{want_tick}: blue_lost");
            assert_eq!(st.red_destroyed as i64, cp["red_destroyed"].as_i64().unwrap(), "{tag} t{want_tick}: red_destroyed");
            let winner = st.winner.map(|f| if f == Faction::Blue { "blue" } else { "red" }).unwrap_or("");
            assert_eq!(winner, cp["winner"].as_str().unwrap(), "{tag} t{want_tick}: winner");
            assert_eq!(st.win_reason, cp["win_reason"].as_str().unwrap(), "{tag} t{want_tick}: win_reason");

            let gu = cp["units"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
            assert_eq!(st.units.len(), gu.len(), "{tag} t{want_tick}: unit count");
            for (u, g) in st.units.iter().zip(gu) {
                let id = g["id"].as_str().unwrap();
                assert_eq!(u.id, id, "{tag} t{want_tick}: unit order");
                assert_eq!(u.pos, axial(g), "{tag} t{want_tick}: pos of {id}");
                assert_eq!(u.strength, g["strength"].as_f64().unwrap(), "{tag} t{want_tick}: strength of {id}");
                let gp: Vec<Axial> = g["path"].as_array().unwrap().iter().map(axial).collect();
                assert_eq!(u.path, gp, "{tag} t{want_tick}: path of {id}");
                let gb = if g["bombard"].is_null() { None } else { Some(axial(&g["bombard"])) };
                assert_eq!(u.bombard_target, gb, "{tag} t{want_tick}: bombard of {id}");
                assert_eq!(u.move_progress as i64, g["mp"].as_i64().unwrap(), "{tag} t{want_tick}: mp of {id}");
                assert_eq!(u.move_required as i64, g["mr"].as_i64().unwrap(), "{tag} t{want_tick}: mr of {id}");
                assert_eq!(u.attack_penalty, g["pen"].as_f64().unwrap(), "{tag} t{want_tick}: penalty of {id}");
            }

            let ge: Vec<&str> = cp["events"].as_array().map(|a| a.iter().map(|e| e.as_str().unwrap()).collect()).unwrap_or_default();
            let re: Vec<&str> = st.events.iter().map(|e| e.summary.as_str()).collect();
            assert_eq!(re, ge, "{tag} t{want_tick}: events");
            let gl: Vec<&str> = cp["logs"].as_array().unwrap().iter().map(|e| e.as_str().unwrap()).collect();
            let rl: Vec<&str> = st.logs.iter().map(|e| e.as_str()).collect();
            assert_eq!(rl, gl, "{tag} t{want_tick}: logs");
        }
    }
}

#[test]
fn pcg_matches_go_reference_stream() {
    // Go: rand.New(rand.NewPCG(1, 2)) 的前三个 Uint64 值（由 Go 实际运行得到）。
    let mut p = Pcg::new(1, 2);
    let got = [p.uint64(), p.uint64(), p.uint64()];
    println!("{:?}", got);
    assert_eq!(got, [0xc4f5a58656eef510, 0x9dcec3ad077dec6c, 0xc8d04605312f8088]);
}
