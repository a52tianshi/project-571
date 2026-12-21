# Project 571 · Rust

游戏的全部服务端代码：规则引擎、游戏本体（对战协议）、自带 AI 指挥官与网页服务，复用 `../frontend/dist` 前端。

| 路径 | 内容 |
|---|---|
| `src/engine.rs` | 规则引擎：开局部署、寻路、炮击 / 步兵火力 / 近战、堆叠、胜负、五个 AI 流派 |
| `src/arena.rs` | 游戏本体与对战协议（TCP + 每行一条 JSON，实时结算），见 `../docs/protocol.md` |
| `src/main.rs` | 网页服务 `project571-rs`（默认 5711） |
| `src/bin/p571-match.rs` | 命令行游戏本体 |
| `src/bin/p571-bot.rs` | 自带 AI 指挥官 |
| `tests/` | 规则测试（`engine.rs`）与真实 TCP 对战测试（`arena.rs`） |
| `examples/` | 统计与诊断工具：`balance`（流派克制矩阵）、`fairness`（同流派蓝红胜率）、`duel`（兵种单挑）、`lethality`（杀伤速度）、`breach`、`stall`、`bench`、`one_game` |

## 运行

```bash
cargo build --release
./target/release/project571-rs           # 网页：http://127.0.0.1:5711（P571_PORT / P571_DIST 可改端口与前端目录）
./target/release/p571-match --port 0 \
  --blue "./target/release/p571-bot --doctrine counter" \
  --red  "./target/release/p571-bot --doctrine spearhead"
```

## 测试与统计

```bash
cargo test --release
cargo run --release --example balance -- 100 30     # 每对流派双方各执蓝红 30 局
cargo run --release --example fairness -- 100 300   # 同流派对打，检查蓝红是否公平
```

规则是确定的：相同种子必得相同对局（`tests/engine.rs` 的 `same_seed_gives_identical_battle`）。
