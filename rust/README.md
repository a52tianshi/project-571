# Project 571 · Rust

游戏的全部服务端代码：规则引擎、游戏本体（对战协议）、自带 AI 指挥官与网页服务，复用 `../frontend/dist` 前端。

| 路径 | 内容 |
|---|---|
| `src/engine.rs` | 规则引擎：开局部署、寻路、炮击 / 步兵火力 / 近战、堆叠、胜负、五个 AI 流派 |
| `src/arena.rs` | 游戏本体与对战协议（TCP + 每行一条 JSON，实时结算），见 `../docs/protocol.md` |
| `src/main.rs` | 网页服务 `project571-rs`（默认 5711） |
| `src/bin/p571-match.rs` | 命令行游戏本体 |
| `src/bin/p571-bot.rs` | 自带 AI 指挥官 |
| `src/bin/p571-desktop.rs` | 桌面观战程序（egui / eframe，需 `--features desktop`） |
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

## 桌面观战程序

```bash
cargo build --release --features desktop        # 同时生成 p571-desktop 与 p571-bot（两者需在同一目录）
./target/release/p571-desktop --size 1000 --blue counter --red spearhead --speed 100 --play
```

- 操作：拖动平移、滚轮 / 捏合缩放、点击格子查看驻军；空格暂停 / 继续，N 单步，F 适配全图。
- 启动参数：`--size` 每方连数、`--blue` / `--red` 流派、`--speed` 每回合毫秒、`--play` 启动即开始；调试用 `--screenshot 路径 --after 秒数`（运行若干秒后把窗口存成 PNG 并退出）。
- 渲染：只画屏幕内可见的格子，底图合成一个网格一次提交给 GPU；缩得很小时兵牌简化成色块。实测 1000 对 1000、10× 倍速稳定每秒 10 回合，游戏本体每回合约 0.6~1.2 ms。
- 中文字体：从系统加载（macOS 冬青黑体 / 华文黑体，Windows 微软雅黑 / 黑体，Linux Noto Sans CJK / 文泉驿）。

## 测试与统计

```bash
cargo test --release
cargo run --release --example balance -- 100 30     # 每对流派双方各执蓝红 30 局
cargo run --release --example fairness -- 100 300   # 同流派对打，检查蓝红是否公平
```

规则是确定的：相同种子必得相同对局（`tests/engine.rs` 的 `same_seed_gives_identical_battle`）。
