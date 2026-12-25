//! AI 擂台：四个大模型各写一个 AI，互相对战、各自改进。一个 AI 一个文件夹（`ai-<名字>/`），
//! 里面 `mod.rs` 是代码、`README.md` 是说明（谁写的、打法、成绩）。
//!
//! | ID | 写它的模型 | 文件夹 |
//! |---|---|---|
//! | `ai-claude` | Claude Opus 5.5 | `ai-claude/` |
//! | `ai-gpt` | gpt-6.2-sol | `ai-gpt/` |
//! | `ai-gemini` | Gemini 4 Carbon | `ai-gemini/` |
//! | `ai-hermes` | DeepSeek V4.1 Flash（Hermes Agent） | `ai-hermes/` |
//! | `ai-deepseek-1214` | DeepSeek-V4.1-Flash-1214 | `ai-deepseek-1214/` |
//!
//! 旧 ID `lab-claude` / `lab-gpt` / `lab-gemini` / `lab-hermes` 仍然认。比赛：`examples/lab_tournament.rs`。
// ---- 内置 AI（随游戏发布，界面里的初级 / 中级 / 高级就是它们）
#[path = "ai-encircle/mod.rs"]
pub mod encircle;
#[path = "ai-recon/mod.rs"]
pub mod recon;
// 四个流派（含初级、中级）在 ai-doctrines/，作为 engine 的子模块编译，见 engine.rs

// ---- 擂台选手（四个大模型各写一个）
#[path = "ai-claude/mod.rs"]
pub mod claude;
#[path = "ai-gemini/mod.rs"]
pub mod gemini;
#[path = "ai-gpt/mod.rs"]
pub mod gpt;
#[path = "ai-hermes/mod.rs"]
pub mod hermes;
#[path = "ai-deepseek-1214/mod.rs"]
pub mod deepseek1214;

/// 旧 ID（第一、二轮叫 `lab-*`）换成现在的 ID；其它原样返回。
pub fn canonical_id(id: &str) -> &str {
    match id {
        "lab-claude" => claude::ID,
        "lab-gpt" => gpt::ID,
        "lab-gemini" => gemini::ID,
        "lab-hermes" => hermes::ID,
        other => other,
    }
}
