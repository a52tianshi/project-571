# 程序架构

对应源码：`rust/src/engine.rs`（规则引擎）、`rust/src/arena.rs`（对战协议与游戏本体）、`rust/src/host.rs`（主机模式）、`rust/src/server.rs`（对战服务器）、`rust/src/ai/`（自带 AI）、`rust/src/bin/p571-desktop/`（桌面客户端）。

---

## 1. 组成：各自独立的进程

| 程序 | 作用 |
|---|---|
| `p571-match` | **游戏本体**。只做规则结算，不带界面。两种用法：<br>· 对战模式：开 TCP 端口等两名指挥官连入，按固定节奏推进一局后退出；<br>· 主机模式 `--host`：自己启动双方指挥官，常驻运行，接受观众连入并响应暂停 / 倍速 / 单步 / 重开 / 换流派 |
| `p571-server` | **对战服务器**：同一个进程里开很多房间，每个房间就是一局游戏本体；另有监控后台和规则网页，见 [对战服务器](./server.md) |
| `p571-bot` | 自带 AI 指挥官：用 `--doctrine <ID>` 指定的 AI 按对战协议下令 |
| 你写的指挥官 | 任何语言，按 [对战协议](./protocol.md) 连入即可（示例 `bots/python/charge_bot.py`） |
| `p571-desktop` | **桌面客户端**（egui，跨平台）。启动后默认进联网大厅，连对战服务器；选本机对战时启动一个 `p571-match --host` 子进程，以观众身份连入，自己不运行规则；也可 `--connect` 连接别处运行的本体，或 `--replay` 放复盘。例外是单机模式（`--solo <AI>`，你亲手指挥一方）：规则和对手 AI 都在本程序里跑 |

```
p571-desktop ──观众（watch / control / frame）──▶ p571-match --host ◀──指挥官（hello / orders / observe）── p571-bot（蓝）
                                                                     ◀──────────────────────────────────── p571-bot 或你的程序（红）
```

- 游戏本体每回合：取出已送到的命令 → 执行 → 推进 → 生成局面数据，**不等任何一方**；protobuf 编解码与网络收发都在各连接自己的线程里，观众或指挥官读得慢只会丢掉旧局面，不会拖慢本体。
- 对局状态全部在内存里，不落库；打完只存复盘文件。
- 早期的网页版对局、账号注册 / 登录已移除（可在 git 历史中找到）。

---

## 2. 编译

```bash
cd rust && cargo build --release                         # 生成 p571-match、p571-bot、p571-server、p571-desktop（需在同一目录）
cargo build --release --no-default-features              # 无图形界面的服务器：只编译本体、对战服务器与指挥官
```
