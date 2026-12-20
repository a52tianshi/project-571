# Project 571

战役级六角格脉冲兵棋（Go + TypeScript + SQLite）。

## 架构设计原则

1. **动静分离（内存推演 vs SQLite 低频归档）**：
   - **单场对局 100% 纯内存运行**（`backend/engine` + `Server.matches` + 内存会话缓存）：每秒脉冲推演、A* 寻路、近战/远程火力结算、堆叠惩罚计算期间对数据库**零读写**；
   - **SQLite（`modernc.org/sqlite` 纯 Go 无 CGO）仅负责低频持久化**（`backend/store/sqlite.go`）：指挥官账号注册/登录、以及单局分出胜负（或主动收兵结算）那一刻的战绩归档入库（幂等防重计）。
2. **信长之野望式可调脉冲推进**：
   - 默认评定暂停下令，空格键启动 **`1 秒 = 1 回合`** 同步脉冲推进（支持 `0.5× / 1× / 2× / 4×` 倍率及 `N` 键单步）。
3. **当前版本（v0.2）战斗机制**：
   - **近战接触 + 远程跨格轰击**：步兵团/突击营在相邻 1 格近战互射；重迫击炮支队（2 格）、步兵山炮队（3 格）可在后排隔空单向轰击且不承受近战反击；
   - **软硬攻 + 装甲穿深检定底座（当前纯步兵阶段）**：完整保留钢四式 `SoftAttack / HardAttack / Defense / Breakthrough / Armor / Piercing / Hardness` 字段与检定公式；当前阶段全为纯步兵（`Hardness = 0`，仅软攻生效）；
   - **双血条预留**：保留 **兵力（Strength）+ 士气（Morale）** 双指标，本版本士气暂冻结不触发溃退，兵力扣至 `0` 彻底歼灭；
   - **无限同格堆叠 + 拥挤惩罚**：友军可无限同格通行与驻扎，但同格每多 1 队，该格全部部队攻防效率 `-18%`（保底 `20%`），鼓励展开阵线分路夹击（多方向合击享 `+20%/路` 加成）。
   - *注：BFS 补给线与包饺子断补判定当前阶段暂不启用。*

## 快速启动

```bash
cd frontend && npm install && npm run build
cd ../backend && go run .
# 打开 http://127.0.0.1:5710（SQLite 自动生成在 backend/data/project571.db）
```

## 测试校验

```bash
cd backend && go vet ./... && go test -v ./...
cd frontend && npm test && npm run check
```
