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

Apple M5（10 核）单回合平均耗时，EvE 开局 150 回合，含状态快照（ms）：

| 每方兵力 | Go（优化前） | Go（优化后） | Rust（优化前） | Rust（优化后） |
|---:|---:|---:|---:|---:|
| 100 | 0.84 | 0.47 | 0.57 | 0.42 |
| 250 | 3.60 | 1.57 | 1.54 | 1.08 |
| 500 | 8.21 | 3.48 | 3.07 | 2.77 |
| 1000 | 24.7 | 8.4 | 7.07 | 5.5 |
| 2500 | 143.7 | 48.9 | 32.7 | 24.0 |

两边做的是同一组**不改变结果**的优化（Go 的对照数据文件重新生成后逐字节不变，Rust 的一致性测试仍通过）：

- 兵种模板由字符串键 map 查找改为数组式查表（Go）/ 枚举（Rust）。
- AI 评分：把与打分位置无关的项预先算进“敌军紧凑视图”，热循环只剩距离、一次随机抖动和三次加法（未命中的加项为 0，`x + 0.0 == x`，运算顺序不变，因此浮点结果逐位相同）。
- A*：预计算每格轴向坐标和 6 个邻格表，全程在格下标上运算；步进代价直接读占位计数表，不再走闭包；堆项里缓存 `f`。`FindPathCells` 与旧 `FindPath` 在随机用例上逐点给出相同路径（有单测）。
- 随机数：Go 直接持有 `*rand.PCG`，不经 `rand.Rand` 的接口调用，`Float64` 构造与标准库一致。
- 连续推进多回合（`/api/tick` 的 `steps`）只在最后生成一次快照（Go `Advance`）；Rust 快照改为借用世界内部数据、序列化时才逐项写出。
- Rust 开启 `lto = "fat"`、`codegen-units = 1`。

目前剩下的底线：AI 评分是 `O(单位 × 敌军)`，且每次评分都要消耗一个随机数（为了与既有对局逐位一致，不能省），随机数的状态更新是串行依赖链。要再快一个数量级需要改变随机数使用方式或评分算法，那样会与现有 Go/Rust 对局不再逐位一致。
