# Project 571

极简六角格脉冲歼灭兵棋（Go + TypeScript + SQLite）。

## 规则与设计文档（`docs/`）

详细机制与精确数值公式均整理在 [`docs/`](./docs/README.md) 目录下：

- [棋盘坐标、脉冲时钟与机动规则](./docs/map-and-movement.md) — 14×10 六角格坐标系、信长式 `1秒 = 1回合` 可暂停脉冲时钟、统一移动距离与 A* 寻路
- [营级模块与部队编制规则](./docs/units-and-templates.md) — 4 种基础营属性表、编制模板合成公式、初始对阵兵力与士气双血条状态
- [战斗结算、堆叠惩罚与全歼胜负规则](./docs/combat-and-stacking.md) — 单回合 7 步结算时序、无限堆叠 `-18%/队` 拥挤惩罚、多路 `+20%/路` 夹击加成、攻防伤害分段公式、近战与跨格远程轰击、全歼判定
- [红方战术 AI 决策逻辑](./docs/ai-opponent.md) — 集火目标评分公式、近战分格包抄反堆叠算法、远程迫击炮被贴脸后撤拉扯（风筝）状态机
- [动静分离架构与 SQLite 结算存储规范](./docs/architecture-and-storage.md) — 单局纯内存零 I/O 运行机制、SQLite 低频表结构与 HTTP 接口清单

## 核心摘要

1. **动静分离**：单场对局 100% 在 Go 内存中推演（每秒脉冲零数据库 I/O）；SQLite（`modernc.org/sqlite`）仅负责指挥官注册登录与单局结束时的战绩幂等结算归档。
2. **纯粹歼灭战**：无地形干扰、无据点抢分，**唯一目标为全歼对方全部部队**。
3. **极简属性与站位博弈**：仅保留 **攻击、防御、射程、速度、兵力**（士气条暂冻结）；前排近战互射、后排迫击炮/山炮跨格单向轰击；同格允许无限堆叠但承受拥挤惩罚，鼓励展开阵线分路包抄夹击。

## 启动与测试

```bash
cd frontend && npm install && npm run build
cd ../backend && go run .
# 浏览器打开 http://127.0.0.1:5710
```

```bash
cd backend && go vet ./... && go test -v ./...
cd frontend && npm test && npm run check
```
