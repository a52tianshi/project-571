//! AI 擂台：几个大模型（Claude / GPT / Gemini / DeepSeek）各写各的 AI，互相对战、各自改进；每个 AI 的流派、作者和优化记录见同目录 README.md。一个 AI 一个文件夹（`ai-<名字>/`），
//! 里面 `mod.rs` 是代码、`README.md` 是说明（谁写的、打法、成绩）。
//!
//! | ID | 写它的模型 | 文件夹 |
//! |---|---|---|
//! | `ai-claude` | Claude Opus 5.5 | `ai-claude/` |
//! | `ai-gpt` | gpt-6.2-sol | `ai-gpt/` |
//! | `ai-gemini` | Gemini 4 Carbon | `ai-gemini/` |
//! | `ai-hermes` | DeepSeek V4.1 Flash（Hermes Agent） | `ai-hermes/` |
//! | `ai-指挥链` | DeepSeek-V4.1-Flash（之后由 Claude Opus 5.5 优化） | `ai-指挥链/` |
//! | `ai-炮台` | Claude Opus 5.5（用户出的打法：护卫炮团 + 骚扰队） | `ai-炮台/` |
//!
//! 旧 ID `lab-claude` / `lab-gpt` / `lab-gemini` / `lab-hermes` 仍然认。比赛：`examples/lab_tournament.rs`。
/// 公共模块：骑兵截击 / 袭炮
pub mod cavalry;
pub mod digging;
pub mod hauling;

// ---- 内置 AI（随游戏发布）
#[path = "ai-encircle/mod.rs"]
pub mod encircle;
#[path = "ai-recon/mod.rs"]
pub mod recon;
// 四个流派在 ai-doctrines/，作为 engine 的子模块编译，见 engine.rs

// ---- 擂台选手（各大模型各写一个，外加用户出打法的 ai-炮台）
#[path = "ai-claude/mod.rs"]
pub mod claude;
#[path = "ai-gemini/mod.rs"]
pub mod gemini;
#[path = "ai-gpt/mod.rs"]
pub mod gpt;
#[path = "ai-hermes/mod.rs"]
pub mod hermes;
#[path = "ai-指挥链/mod.rs"]
pub mod zhihuilian;
#[path = "ai-炮台/mod.rs"]
pub mod paotai;

// ---- 战役专用（不进擂台、不进普通对战的下拉框）
#[path = "ai-守城/mod.rs"]
pub mod shoucheng;
#[path = "ai-解围/mod.rs"]
pub mod jiewei;
#[path = "ai-围歼/mod.rs"]
pub mod weijian;

/// 旧 ID（第一、二轮叫 `lab-*`；以前的三档难度 `easy` / `medium` / `hard`）换成现在的 ID；其它原样返回。
pub fn canonical_id(id: &str) -> &str {
    match id {
        "lab-claude" => claude::ID,
        "lab-gpt" => gpt::ID,
        "lab-gemini" => gemini::ID,
        "lab-hermes" => hermes::ID,
        "easy" => "attrition",
        "medium" => "counter",
        "hard" => encircle::ID,
        other => other,
    }
}
