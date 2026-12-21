# Project 571

极简六角格脉冲歼灭兵棋（Rust + TypeScript）。

## 规则与设计文档（`docs/`）

详细机制与精确数值公式均整理在 [`docs/`](./docs/README.md) 目录下：

- [棋盘坐标、脉冲时钟、机动与游戏模式](./docs/map-and-movement.md) — `92×64`（默认，随规模放大）六角格坐标系、信长式 `1秒 = 1回合` 可暂停脉冲时钟、统一移动距离、`人打 AI (PvE)` 与 `AI 打 AI (EvE)` 双模式（人打 AI 已停用，网页只提供 AI 打 AI 观战）
- [兵种属性与 100v100 初始编制](./docs/units-and-templates.md) — 仅保留 **普通步兵** 与 **普通炮兵** 两种纯粹兵种，双方各 `80 步兵 + 20 炮兵` 对称列阵
- [战斗结算、堆叠惩罚与全歼胜负规则](./docs/combat-and-stacking.md) — 单回合结算时序、**同格堆叠仅降攻击（`-18%/队`）防御不变**、多路 `+20%/路` 夹击加成、攻防伤害公式、全歼判定
- [双边通用战术 AI 决策逻辑](./docs/ai-opponent.md) — 集火目标评分公式、步兵 `slotLoad` 反堆叠分格包抄、炮兵被贴脸后撤拉扯（风筝）状态机
- [服务端架构与接口](./docs/architecture-and-storage.md) — 网页服务、游戏本体与指挥官进程的分工，HTTP 接口清单

## 桌面观战程序（egui，跨平台）

原生桌面版，macOS / Windows / Linux 通用；游戏本体在程序内运行，蓝红双方仍是两个独立的 `p571-bot` 进程。支持滚轮缩放、拖动平移、点击格子查看驻军，大规模时自动简化兵牌。

```bash
cd rust && cargo build --release --features desktop
./target/release/p571-desktop                       # 可选：--size 1000 --blue counter --red spearhead --speed 100 --play
```

## 程序对战（游戏本体 + 两个独立指挥官进程）

游戏本体只管规则和推进回合，蓝红双方各由一个独立进程下令，指挥官可以用任何语言写（TCP + 每行一条 JSON）。人机、PvP、机机都走同一套流程，详见 [`docs/protocol.md`](./docs/protocol.md)。

```bash
cd rust && cargo build --release
./target/release/p571-match --port 0 \
  --blue "python3 ../bots/python/charge_bot.py" \
  --red  "./target/release/p571-bot --doctrine counter"
```

## 启动与测试

```bash
cd frontend && npm install && npm run build
cd ../rust && cargo build --release && ./target/release/project571-rs
# 浏览器打开 http://127.0.0.1:5711
```

```bash
cd rust && cargo test --release
cd frontend && npm test && npm run check
```
