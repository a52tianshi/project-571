# 动静分离架构与 SQLite 结算存储规范

对应源码：`backend/main.go`、`backend/store/sqlite.go`。

---

## 1. 高频纯内存 vs 低频 SQLite 边界

| 数据类别 | 存储介质 | 触发时机 | 数据库读写频率 |
|---|---|---|---|
| **单局活跃沙盘**（默认 5888 格地图、200 个连的坐标/兵力/命令、交战事件、日志） | Go 内存 `Server.matches` | `/api/state`、`/api/order`、`/api/tick` | **0 次 SQLite 读写** |
| **会话鉴权缓存** | Go 内存 `Server.sessions` | 每次请求读 Cookie 命中内存 Map | **对局期间 0 次 SQLite 读取** |
| **账号注册 / 登录 / 登出** | SQLite（`users`、`sessions`） | 用户主动操作 | 低频单次写入 |
| **人打 AI (`pve`) 胜负结算归档** | SQLite（`match_records` + `users` 胜负场次） | `pve` 对局一方全灭或点击「收兵结算」时 | **每局仅 1 次 SQLite 事务写入**（`AI 打 AI` 观战局不写库） |

---

## 2. HTTP 接口清单

| 方法与路径 | 访问存储 | 功能说明 |
|---|---|---|
| `GET /api/auth/me` | 内存缓存 | 获取当前登录指挥官信息与胜负总战绩 |
| `POST /api/auth/register` | SQLite 写 + 内存缓存 | 注册指挥官账号并下发会话 Cookie |
| `POST /api/auth/login` | SQLite 读/写 + 内存缓存 | 登录账号并下发会话 Cookie |
| `POST /api/auth/logout` | SQLite 删 + 内存清理 | 退出登录 |
| `GET /api/matches/history` | SQLite 读 | 查询最近 15 场已结算的人打 AI 战役记录 |
| `GET /api/state` | **纯内存** | 拉取当前活跃对局快照 |
| `POST /api/order` | **纯内存** | `pve` 模式下向单支或多支蓝方部队（`unit_ids`）下达行军/进攻/炮击/固守命令 |
| `POST /api/ai` | **纯内存** | 实时切换蓝方（`blue_ai`）与红方（`red_ai`）的 AI 战术流派 |
| `POST /api/tick` | **纯内存**（仅 `pve` 刚分胜负时落库 1 次） | 推进 `steps`（默认 1）个脉冲回合 |
| `POST /api/surrender` | **纯内存** + 1 次 SQLite 结算 | `pve` 模式下主动收兵结束并归档结算 |
| `POST /api/reset` | **纯内存** | 重开一局新随机种子的沙盘，支持传入 `mode`、`blue_ai`、`red_ai`、`units_per_side`（每方兵力，默认 `100`；省略则沿用上一局，范围 `10..2500`，超出自动夹取） |
