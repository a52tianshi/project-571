# 程序架构

对应源码：`rust/src/engine.rs`（规则引擎）、`rust/src/arena.rs`（对战协议与游戏本体）、`rust/src/host.rs`（主机模式）、`rust/src/bin/p571-desktop.rs`（桌面观战）。

---

## 1. 组成：四类独立进程

| 程序 | 作用 |
|---|---|
| `p571-match` | **游戏本体**。只做规则结算，不带界面。两种用法：<br>· 对战模式：开 TCP 端口等两名指挥官连入，按固定节奏推进一局后退出；<br>· 主机模式 `--host`：自己启动双方指挥官，常驻运行，接受观众连入并响应暂停 / 倍速 / 单步 / 重开 / 换流派 |
| `p571-bot` | 自带 AI 指挥官：用内置流派按对战协议下令 |
| 你写的指挥官 | 任何语言，按 [对战协议](./protocol.md) 连入即可（示例 `bots/python/charge_bot.py`） |
| `p571-desktop` | **桌面观战程序**（egui，跨平台）。不运行规则：默认启动一个 `p571-match --host` 子进程，以观众身份连入，只负责画图与发送控制命令；也可 `--connect` 连接别处运行的本体 |

```
p571-desktop ──观众（watch / control / frame）──▶ p571-match --host ◀──指挥官（hello / orders / observe）── p571-bot（蓝）
                                                                     ◀──────────────────────────────────── p571-bot 或你的程序（红）
```

- 游戏本体每回合：取出已送到的命令 → 执行 → 推进 → 生成局面数据，**不等任何一方**；protobuf 编解码与网络收发都在各连接自己的线程里，观众或指挥官读得慢只会丢掉旧局面，不会拖慢本体。
- 对局状态全部在内存里，不落库。
- 网页版、账号注册 / 登录与人打 AI 模式已移除（可在 git 历史中找到）。

---

## 2. 编译

```bash
cd rust && cargo build --release                         # 生成 p571-match、p571-bot、p571-desktop（需在同一目录）
cargo build --release --no-default-features              # 无图形界面的服务器：只编译本体与指挥官
```
