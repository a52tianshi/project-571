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
pub mod court;
pub mod revolt;
pub mod pact;
pub mod grand;
pub mod brains;
pub mod chronicle;
pub mod room;
pub mod save;
pub mod nation;
pub mod region;
pub mod tape;
// 内置 AI 搬进了 ai/ 目录；保留原来的路径，外部代码和示例照常用 `project571_rs::encircle` 等
pub use ai::{encircle, recon};

/// Windows 自带的内存分配器慢，换成 mimalloc；所有程序、测试都用它。别的系统不变。
#[cfg(windows)]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;
