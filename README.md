# Project 571

极简六角格脉冲歼灭兵棋（Rust + TypeScript）。

## 规则与设计文档（`docs/`）

详细机制与精确数值公式均整理在 [`docs/`](./docs/README.md) 目录下：

- [棋盘坐标、脉冲时钟、机动与游戏模式](./docs/map-and-movement.md) — `92×64`（默认，随规模放大）六角格坐标系、信长式 `1秒 = 1回合` 可暂停脉冲时钟、统一移动距离、`人打 AI (PvE)` 与 `AI 打 AI (EvE)` 双模式（人打 AI 已移除，只有 AI 打 AI 观战）
- [兵种属性与 100v100 初始编制](./docs/units-and-templates.md) — 仅保留 **普通步兵** 与 **普通炮兵** 两种纯粹兵种，双方各 `80 步兵 + 20 炮兵` 对称列阵
- [战斗结算、堆叠惩罚与胜负规则](./docs/combat-and-stacking.md) — 单回合结算时序、**同格堆叠仅降攻击（`-18%/队`）防御不变**、多路 `+20%/路` 夹击加成、攻防伤害公式；**战争迷雾（视野 10 格 ≈ 5 km）**；胜负：**攻占敌方大本营**或全歼对手
- [双边通用战术 AI 决策逻辑](./docs/ai-opponent.md) — 集火目标评分公式、步兵 `slotLoad` 反堆叠分格包抄、炮兵被贴脸后撤拉扯（风筝）状态机；新 AI「合围歼灭」（同步接敌、凑方向围攻、步炮协同，对内置五个流派实测 98%～100%）
- [程序架构](./docs/architecture-and-storage.md) — 游戏本体、指挥官、桌面观战程序各自独立的进程分工

## 桌面观战程序（egui，跨平台）

原生桌面版，macOS / Windows / Linux 通用。默认 3D 战场：兵牌仿《钢铁雄心 3》正面朝上平躺在地图上、有厚度和投影，同格叠成一摞；可倾斜旋转镜头，顶栏可切回 2D。桌面程序**不运行规则**：它启动独立的游戏本体进程 `p571-match --host`，以观众身份连入；蓝红双方是本体启动的两个独立指挥官进程。

```bash
cd rust && cargo build --release
./target/release/p571-desktop                       # 可选：--size 1000 --blue hard --red medium --speed 100 --play
./target/release/p571-desktop --red-cmd "python3 ../bots/python/charge_bot.py"   # 红方换成你写的程序
./target/release/p571-desktop --connect 127.0.0.1:5800                         # 观看已在运行的 p571-match --host
```

## 程序对战（游戏本体 + 两个独立指挥官进程）

游戏本体只管规则和推进回合，蓝红双方各由一个独立进程下令，指挥官可以用任何语言写（TCP + protobuf，定义在 `proto/p571.proto`，局面只发变化）。人机、PvP、机机都走同一套流程，详见 [`docs/protocol.md`](./docs/protocol.md)。

```bash
cd rust && cargo build --release
./target/release/p571-match --port 0 \
  --blue "python3 ../bots/python/charge_bot.py" \
  --red  "./target/release/p571-bot --doctrine medium"
```

## 测试

```bash
cd rust && cargo test --release
```
