# 服务端架构与接口

对应源码：`rust/src/main.rs`（网页服务）、`rust/src/arena.rs`（游戏本体与对战协议）、`rust/src/engine.rs`（规则引擎）。

---

## 1. 组成

| 程序 | 作用 |
|---|---|
| `project571-rs` | 网页服务（默认 `http://127.0.0.1:5711`，环境变量 `P571_PORT` 可改）：提供前端页面与 `/api/*` 接口；每局内含一个游戏本体（`arena::Session`），AI 方由它启动的 `p571-bot` 进程指挥 |
| `p571-match` | 命令行游戏本体：开 TCP 端口等两名指挥官连入，按固定节奏实时推进一局 |
| `p571-bot` | 自带 AI 指挥官：用内置流派按对战协议下令 |

- 游戏本体只做结算：每回合取出已送到的命令 → 执行 → 推进 → 发布新局面，**不等任何一方**；JSON 解析、序列化与网络收发在每个连接自己的线程里。协议详见 [`protocol.md`](./protocol.md)。
- 对局状态全部在内存里，不落库。

> 账号注册 / 登录与人打 AI 战绩存档原先只在已移除的 Go 版服务里实现，Rust 版暂未实现：`/api/auth/me` 恒返回未登录，`register` / `login` 返回 501，`/api/matches/history` 返回空列表。

---

## 2. HTTP 接口

| 方法与路径 | 功能 |
|---|---|
| `GET /api/state` | 当前对局完整快照（含全部格子数据） |
| `POST /api/tick` | 推进 `steps`（默认 1，最多 20）个回合；返回**轻量快照**：不带 `tiles`，改给 `tile_ctrl`（每格一个字母，`b` 蓝 / `r` 红） |
| `POST /api/order` | 人打 AI 模式下给蓝方部队（`unit_ids`）下令：前往 / 进攻 / 炮击（`q`、`r`）或固守（`hold`）；一组步兵会自动分散站位 |
| `POST /api/ai` | 切换蓝方（`blue_ai`）/ 红方（`red_ai`）流派：关掉该方旧的指挥官进程，换新流派的进程接入 |
| `POST /api/reset` | 重开一局：`mode`（`pve` 人打 AI / `eve` AI 打 AI）、`blue_ai`、`red_ai`、`units_per_side`（每方连数，默认 `100`，范围 `10..2500`，省略则沿用上一局） |
| `POST /api/surrender` | 人打 AI 模式下收兵认输 |
| `GET /api/auth/me`、`POST /api/auth/*`、`GET /api/matches/history` | 占位（见上方说明） |
