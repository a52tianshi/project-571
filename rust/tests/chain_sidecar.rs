//! 指挥链侧车文件：录像时自动记下双方指挥链，回放右边的面板读它。
use project571_rs::replay::merge_chain;

#[test]
fn merges_both_sides_by_tick() {
    let blue = "=== 0 ===\n师部 (L0,上级None) [固守]\n  一团 (L1,上级Some(0)) [守备]\n=== 8 ===\n师部 (L0,上级None) [总攻]\n";
    let out = merge_chain(("甲", Some(blue)), ("乙", None)).unwrap();
    let want = "=== 0 ===\n【蓝方 甲】\n  师部 (L0,上级None) [固守]\n    一团 (L1,上级Some(0)) [守备]\n【红方 乙】\n  （这家 AI 没有编制，各连单独决策）\n=== 8 ===\n【蓝方 甲】\n  师部 (L0,上级None) [总攻]\n【红方 乙】\n  （这家 AI 没有编制，各连单独决策）\n";
    assert_eq!(out, want);
}

#[test]
fn nothing_to_write_when_no_side_has_a_chain() {
    assert_eq!(merge_chain(("甲", None), ("乙", Some(""))), None);
}
