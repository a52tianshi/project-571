# 动静分离架构与 SQLite 结算存储规范

对应源码：`backend/main.go`、`backend/store/sqlite.go`。

---

## 1. 核心架构边界：高频纯内存 vs 低频 SQLite

为保证 `1 秒 1 回合`（及 `4×` 倍速下 `0.25 秒 1 回合`）脉冲推演绝对流畅且无磁盘锁竞争，服务端严格执行**动静分离**：

| 数据类别 | 存储介质 | 触发时机 | 数据库读写频率 |
|---|---|---|---|
| **活跃对局状态**（棋盘、部队坐标、兵力、行军进度、战斗事件、战报日志） | Go 进程内存 `Server.matches`（`map[string]*engine.World`） | `/api/state`、`/api/order`、`/api/template`、`/api/tick` | **0 次 SQLite 读写** |
| **登录态鉴权查询** | Go 进程内存 `Server.sessions` 缓存表 | 每次请求读取 Cookie `p571_session` 直接命中内存 Map | **对局期间 0 次 SQLite 读取**（仅服务重启后首次未知 token 回源 1 次） |
| **账号注册 / 登录 / 登出** | SQLite（`users`、`sessions`） | 用户主动点击登录、注册或登出 | 低频单次写入 |
| **单局胜负结算归档** | SQLite（`match_records` + 更新 `users` 胜负计数） | 对局分出胜负（一方全灭）或玩家点击「收兵结算」的那一刻 | **每局仅 1 次 SQLite 事务写入** |

- **游客无缝转正**：未登录状态下试玩的内存对局挂在 `"guest"` 槽位；当玩家中途注册或登录时，若账号名下尚无活跃对局，`attachGuestMatchIfEmpty` 会直接把当前内存局无缝迁移到 `"user:<id>"` 名下，打完照常计入战绩。

---

## 2. SQLite 数据库表结构（WAL 模式）

数据库采用纯 Go 实现、无 CGO 依赖的 `modernc.org/sqlite`，默认存储于 `backend/data/project571.db`（可通过环境变量 `P571_DB` 指定），单连接串行写避免 `SQLITE_BUSY`。

### 2.1 `users`（指挥官账号与累计战绩表）
| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | `INTEGER PRIMARY KEY AUTOINCREMENT` | 用户唯一 ID |
| `username` | `TEXT NOT NULL UNIQUE COLLATE NOCASE` | 指挥官代号（2–24 字符，大小写不敏感唯一） |
| `password_hash` | `TEXT NOT NULL` | 16 字节随机盐 + 8192 轮迭代 SHA-256 派生摘要 |
| `wins` | `INTEGER NOT NULL DEFAULT 0` | 累计全歼获胜场次 |
| `losses` | `INTEGER NOT NULL DEFAULT 0` | 累计失利/收兵场次 |
| `created_at` | `DATETIME NOT NULL` | 注册时间（UTC） |

### 2.2 `sessions`（持久化登录会话表）
| 字段 | 类型 | 说明 |
|---|---|---|
| `token` | `TEXT PRIMARY KEY` | 32 字节加密随机十六进制令牌（写入 `HttpOnly` Cookie `p571_session`） |
| `user_id` | `INTEGER NOT NULL` | 外键关联 `users(id)` |
| `expires_at` | `DATETIME NOT NULL` | 过期时间（默认 30 天） |

### 2.3 `match_records`（对局结算历史档案表）
| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | `TEXT PRIMARY KEY` | 对局唯一标识（如 `m-3f8a...`，用于 `INSERT OR IGNORE` 幂等防重） |
| `user_id` | `INTEGER NOT NULL` | 外键关联 `users(id)` |
| `scenario_title` | `TEXT NOT NULL` | 战役剧本名称 |
| `winner` | `TEXT NOT NULL` | 获胜阵营（`"blue"` 或 `"red"`） |
| `win_reason` | `TEXT NOT NULL` | 结算原因（如全歼敌军、全军覆没、主动收兵） |
| `ticks` | `INTEGER NOT NULL` | 本局总耗时脉冲回合数 |
| `units_lost` | `INTEGER NOT NULL` | 蓝方本局阵亡部队数 |
| `enemies_destroyed` | `INTEGER NOT NULL` | 蓝方本局歼灭红军部队数 |
| `started_at` | `DATETIME NOT NULL` | 开局时间（UTC） |
| `settled_at` | `DATETIME NOT NULL` | 结算归档时间（UTC） |

---

## 3. HTTP 接口清单

| 方法与路径 | 访问存储 | 功能说明 |
|---|---|---|
| `GET /api/auth/me` | 内存会话缓存（未命中回源 SQLite） | 获取当前登录指挥官信息与胜负总战绩 |
| `POST /api/auth/register` | SQLite 写 + 内存缓存 | 注册新指挥官账号并下发会话 Cookie |
| `POST /api/auth/login` | SQLite 读/写 + 内存缓存 | 登录账号并下发会话 Cookie |
| `POST /api/auth/logout` | SQLite 删 + 内存清理 | 退出登录并清除会话 |
| `GET /api/matches/history` | SQLite 读 | 查询当前用户最近 15 场已结算战役记录 |
| `GET /api/state` | **纯内存** | 拉取当前活跃对局完整快照 |
| `POST /api/order` | **纯内存** | 向单支部队或同格全栈（`unit_ids`）下达移动/进攻/轰击/固守命令 |
| `POST /api/template` | **纯内存** | 实时增删蓝方编制模板下辖营级构成 |
| `POST /api/tick` | **纯内存**（仅当本步刚分出胜负时触发 1 次 SQLite 结算） | 推进 `steps`（默认 1）个脉冲回合 |
| `POST /api/surrender` | **纯内存** + 1 次 SQLite 结算 | 主动结束当前对局并按失利归档结算 |
| `POST /api/reset` | **纯内存** | 重新初始化一局新的内存沙盘 |
