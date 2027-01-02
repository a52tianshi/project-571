//! 存档：读出来接着打，和没停过的那一局每一项都一样。
use project571_rs::grand::*;
use project571_rs::nation::Nation;
use project571_rs::save;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

fn map() -> &'static Nation {
    static MAP: OnceLock<Nation> = OnceLock::new();
    MAP.get_or_init(|| Nation::load_war("data/zhejiang.map").unwrap())
}

fn play(g: &mut Grand, staff: &mut Vec<Staff>, days: f64) {
    for _ in 0..(days * DAY) as i32 {
        enlist(staff, g);
        turn(staff, g);
        g.advance();
        staff.iter_mut().for_each(|s| s.log.clear());
    }
}

fn file(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("p571-{}-{name}.p571s", std::process::id()))
}

/// 全部状态；表的先后不算。
fn all(g: &Grand, staff: &[Staff]) -> serde_json::Value {
    serde_json::from_slice(&save::freeze(g, staff, &HashMap::new()).unwrap()).unwrap()
}

/// 哪一项不一样：报出路径，不然几兆的 JSON 没法看。
fn same(a: &serde_json::Value, b: &serde_json::Value, at: &str) {
    use serde_json::Value::*;
    match (a, b) {
        (Object(x), Object(y)) if x.keys().eq(y.keys()) => x.iter().for_each(|(k, v)| same(v, &y[k], &format!("{at}.{k}"))),
        (Array(x), Array(y)) if x.len() == y.len() => x.iter().zip(y).enumerate().for_each(|(i, (v, w))| same(v, w, &format!("{at}[{i}]"))),
        _ => assert!(a == b, "{at}：{} ≠ {}", a.to_string().chars().take(200).collect::<std::string::String>(), b.to_string().chars().take(200).collect::<std::string::String>()),
    }
}

/// 五派 AI 混战，第 5、25 天各存一次（一次在半夜、一次在白天），读出来再打 5 天
#[test]
fn a_loaded_war_goes_on_exactly_as_if_never_stopped() {
    let (mut g, mut staff) = (Grand::new(map(), 31), Vec::new());
    for (k, days) in [5.3, 20.45].into_iter().enumerate() {
        play(&mut g, &mut staff, days);
        let (f, body) = (file(&format!("go{k}")), save::freeze(&g, &staff, &HashMap::new()).unwrap());
        save::write(&f, &save::card(&g, None), &body).unwrap();
        let mut x = save::read(&f, map()).unwrap();
        std::fs::remove_file(&f).unwrap();
        same(&all(&g, &staff), &all(&x.g, &x.staff), "刚读出来");
        play(&mut g, &mut staff, 5.0);
        play(&mut x.g, &mut x.staff, 5.0);
        same(&all(&g, &staff), &all(&x.g, &x.staff), "又打了 5 天");
    }
    assert!(!g.bats.is_empty() && g.sites.iter().any(|s| s.taken > 0), "打起来了才算数");
}

/// 坏文件、别的版本、别的图：说清楚，不崩
#[test]
fn broken_files_are_refused() {
    let (mut g, mut staff) = (Grand::new(map(), 1), Vec::new());
    play(&mut g, &mut staff, 0.1);
    let (f, body) = (file("bad"), save::freeze(&g, &staff, &HashMap::new()).unwrap());
    let card = save::card(&g, Some(3));
    save::write(&f, &card, &body).unwrap();
    assert_eq!(save::peek(&f).unwrap(), card);
    let good = std::fs::read(&f).unwrap();
    let why = |b: &[u8]| {
        std::fs::write(&f, b).unwrap();
        save::read(&f, map()).err().map_or(String::new(), |e| e.to_string())
    };
    assert_eq!(why(&good), "");
    assert!(why(&good[..good.len() / 2]).contains("坏了"));
    assert!(why(b"hello").contains("不是存档"));
    save::write(&f, &save::Card { format: 999, ..card.clone() }, &body).unwrap();
    assert!(save::read(&f, map()).err().unwrap().to_string().contains("别的版本"));
    save::write(&f, &save::Card { map: "33+36".into(), ..card.clone() }, &body).unwrap();
    assert!(save::read(&f, map()).err().unwrap().to_string().contains("另一张图"));
    save::write(&f, &save::Card { me: Some(5000), ..card }, &body).unwrap();
    assert!(save::read(&f, map()).is_err());
    std::fs::remove_file(&f).unwrap();
}
