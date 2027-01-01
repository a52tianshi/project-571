pub mod arena;
pub mod replay;
pub mod commentary;
pub mod ai;
pub mod server;
pub mod pb;
pub mod wire;
pub mod engine;
pub mod grid;
pub mod campaign;
pub mod terrain;
pub mod host;
pub mod grand;
pub mod brains;
pub mod chronicle;
pub mod room;
pub mod nation;
// 内置 AI 搬进了 ai/ 目录；保留原来的路径，外部代码和示例照常用 `project571_rs::encircle` 等
pub use ai::{encircle, recon};
