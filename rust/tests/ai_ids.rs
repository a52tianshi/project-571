//! 自带 AI 的 ID 与名称：没有难度档，一律用原名；旧档位 ID 只当别名。
use project571_rs::arena::{all_builtin_ais, brain_by_id, builtin_ai_name};

#[test]
fn no_difficulty_tiers_listed() {
    let ais = all_builtin_ais();
    for (id, name) in &ais {
        assert!(!["easy", "medium", "hard"].contains(id), "还列着难度档 {id}");
        assert!(!["初级", "中级", "高级"].iter().any(|t| name.contains(t)), "名称还带难度：{name}");
        assert!(brain_by_id(id).is_some(), "列出的 AI 取不到：{id}");
    }
    let mut ids: Vec<_> = ais.iter().map(|a| a.0).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), ais.len(), "列表里有重复 ID");
}

#[test]
fn old_tier_ids_still_work() {
    for (old, new) in [("easy", "attrition"), ("medium", "counter"), ("hard", "encircle")] {
        assert!(brain_by_id(old).is_some());
        assert_eq!(builtin_ai_name(old), builtin_ai_name(new));
    }
}
