# Project 571 · Rust 版

`backend/`（Go）的**逻辑等价**重写，Go 代码原样保留。Rust 版只替换对局引擎与 HTTP 接口，复用同一份前端（`frontend/dist`）。

## 范围

| 模块 | Go 版 | Rust 版 |
|---|---|---|
| 战斗引擎（六角格、A*、炮击/近战、堆叠、AI 四流派、规模化开局） | ✅ | ✅ `src/engine.rs`，逐函数对应 |
| 对局接口 `/api/state` `/api/tick` `/api/order` `/api/ai` `/api/surrender` `/api/reset` | ✅ | ✅ `src/main.rs`（单局，无会话分桶） |
| 账号注册/登录、SQLite 战绩（`/api/auth/*`、`/api/matches/history`） | ✅ | ❌ 未移植：`me` 恒返回未登录，`register/login` 返回 501，`history` 返回空 |

## 运行

```bash
cd rust
cargo run --release          # http://127.0.0.1:5711（Go 版是 5710，可并存）
```

环境变量：`P571_PORT`（默认 `5711`）、`P571_DIST`（前端目录，默认 `frontend/dist`）。

## 一致性验证

Rust 引擎与 Go 引擎在**同一随机种子**下逐回合比对：部队位置、兵力（浮点逐位相等）、路径、炮击目标、行军进度、堆叠惩罚、战斗事件与日志。

- 随机数：`Pcg` 是 Go `math/rand/v2` 的 PCG-DXSM 的位级移植（`pcg_matches_go_reference_stream` 校验）。
- 基准文件 `tests/golden/go_amd64.json` 由 Go 侧 `TestDumpGolden` 生成。**必须用 `GOARCH=amd64`**：Go 在 arm64 上会把 `x*y+z` 融合成 FMA，Rust 不会，浮点末位会不同。

```bash
cargo test --release                       # 与基准文件比对（4 组流派对战 100v100 + 30v30 + 250v250）

# 重新生成基准（需要 Rosetta 或 x86_64 机器）
cd ../backend
P571_GOLDEN_OUT=$PWD/../rust/tests/golden/go_amd64.json GOARCH=amd64 \
  go test ./engine -run TestDumpGolden -count=1
# 逐回合基准：再加 P571_GOLDEN_ALL=1，并以 P571_GOLDEN_FILE=<文件> 运行 cargo test
```

## 性能

```bash
cargo run --release --example bench
```

Apple M5 上每方兵力下单回合平均耗时（开局 150 回合，EvE，含/不含状态快照）见提交说明；引擎保持与 Go 相同的 `O(单位 × 敌军)` 评分算法，提速来自内存布局与无 GC。
