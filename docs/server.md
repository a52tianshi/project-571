# 对战服务器（匹配器 + 后台）

`p571-server` 部署在公网服务器上，一个进程同时提供两个端口：

| 端口 | 用途 |
|---|---|
| **5710**（TCP） | 对战端口。指挥官按 [protocol.md](./protocol.md) 的协议连入。服务器负责配对、开房间、实时推进对局。 |
| **571**（HTTP） | 监控后台，见下文。 |

## 房间

- **配对**：每个房间一局对战、一条线程。凑齐两方就开打，按固定节奏实时推进，默认每回合 200 ms。
- **进哪个房间**：由 hello 的 `room` / `vs` / `size` 字段决定，不带就自动配对，见 [protocol.md](./protocol.md) 的 hello 一节。
- **服务器派的 AI 对手**：带 `"vs":"hard"` 时，服务器在本机启动一个 `p571-bot` 进程，它连回服务器、进同一个房间。档位见 [ai-opponent.md](./ai-opponent.md) 的"三档难度"一节。
- **等人**：最多等 10 分钟。等的人中途断开，座位就空出来；请了 AI 的房间，开房的人走了就直接关掉。
- **断线**：对局中一方断线超过 30 秒判负；双方都断线超过 5 秒，对局作废。
- **上限**：默认同时最多 6 个房间，每方 50～250 连，单局最多 3000 回合（约 10 分钟）。

## 后台（HTTP，默认 571 端口）

用 HTTP Basic 认证，用户名 `admin`，密码来自环境变量 `P571_ADMIN_PASSWORD` 或 `--password-file`。

| 路径 | 内容 |
|---|---|
| `/` | 监控页（TypeScript 写的单页，源码 `web/admin/src/app.ts`，编译产物嵌在程序里），每 2 秒刷新。 |
| `/api/status` | 同样数据的 JSON。 |
| `/healthz` | 健康检查，返回 `ok`，同样需要登录。 |

监控页显示：

- **本机**：整机与本服务的 CPU、内存（整机已用 / 本服务常驻）、网卡收发速率，带近 10 分钟曲线。数据读 Linux 的 `/proc`，其他系统上显示为 0。
- **每帧耗时与可靠性**：所有房间最近 60 秒的帧耗时 P50 / P95 / P99 / 最大。一帧就是游戏本体推进一回合，预算 10 ms。另外统计两种问题帧：
  - 超预算帧：耗时超过 10 ms；
  - 晚开始的帧：比预定时刻晚了半个回合以上才开始。
  - 可靠性 = 1 −（超预算帧 + 晚开始的帧）/ 总帧数。
- **房间**：房间名、状态（等人 / 对战中）、谁打谁（断线的一方划掉）、第几回合、剩余连数、本房间的帧耗时与问题帧数。
- **最近结束的 30 局**：对阵、胜方、回合数、时长、结果。

## 构建与运行

```bash
# 监控页（改了 web/admin/src/app.ts 才需要；编译产物 web/admin/dist/app.js 已提交）
cd web/admin && npm install && npm run build

# 服务器（无图形界面，不编译桌面程序）
cd rust && cargo build --release --no-default-features --bin p571-server --bin p571-bot
P571_ADMIN_PASSWORD=xxx ./target/release/p571-server --game 0.0.0.0:5710 --admin 0.0.0.0:571
```

更多参数见 `p571-server --help`。普通用户绑定 1024 以下的端口（571）需要先放开一次：

```bash
echo 'net.ipv4.ip_unprivileged_port_start=571' | sudo tee /etc/sysctl.d/60-p571.conf && sudo sysctl --system
```

部署脚本是 `deploy/bd.sh`，做以下几件事：
1. 在本机交叉编译出静态 Linux 程序（`x86_64-unknown-linux-musl`，用 Rust 自带的 `rust-lld` 链接）。服务器上不需要编译器。
2. 上传到服务器的 `~/apps/project-571/bin`。
3. 首次部署时生成后台密码 `~/.config/p571/admin-password`。
4. 用 cron 保活：开机启动，每分钟检查一次进程（`deploy/run.sh`）。
