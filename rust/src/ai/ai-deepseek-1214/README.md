# ai-deepseek-1214

| | |
|---|---|
| ID | `ai-deepseek-1214` |
| 写它的模型 | **DeepSeek-V4.1-Flash-1214** |
| 代码 | [mod.rs](./mod.rs)，1 个文件，独立实现（没有复用其它 ai 的代码） |

擂台规则：只能用迷雾下看得见的局面（`plan()` 传进来的 `World`）；每回合平均 20 ms 预算。

## 打法：编队整编派

开局把 80 个步兵编成四个建制单位，各给一个任务，整场不换编：

| 编制 | 兵力 | 任务 |
|---|---:|---|
| **守备营** | 2 + 6 连 | 大本营 2 连叠守 + 6 邻格各 1 连成「刺猬环」，全部停着挖壕 |
| **一线团** | 约 45 连 | 大本营前方 16 列、逐行一个连（含两翼走廊哨兵）列成控制区战线；停 4 回合展开 |
| **突击旅** | 南北各 1 个营，每营约 10 连 | 走地图最外两行绕到敌方大本营上下 11 行集齐，多方向夹击夺城、死守 96 回合 |
| **预备营** | 余下步兵 | 待命在战线后 4 列；补线、侧击贴线之敌、回援大本营 |
| **师属炮兵群** | 20 门 | 战线下 4~8 列错列，一格一炮，逐门核算杀伤（优先敌炮兵、大本营附近、贴线之敌） |

## 指挥链与状态

每回合维护一棵编制树（`Ai::forms`，节点 `Formation { name, level, parent, children, units, state, since, anchor }`），
`plan()` 开头先刷状态、再按状态出招；`Ai::chain_report()` 可以打印整条链的当前快照：

```
师 (L0) [Command] x0
  守备营 (L2) [Garrison] x8        大本营 8 格内有敌 → Engage（反击）
  一线团 (L1) [Hold]              任一营 Engage → Engage
    一线团·北营 (L2) [Hold] x14   贴线 2 格内有敌 → Engage
    一线团·中营 (L2) [Hold] x17
    一线团·南营 (L2) [Hold] x14
  突击旅 (L1) [Assault]           Flank → Stage → Assault（任一营到 Assault 即旅到）
    突击旅·北营 (L2) [Assault] x10
    突击旅·南营 (L2) [Assault] x10
  预备营 (L2) [Reserve] x7        Reserve（待命）→ Reinforce（补线/侧击）→ Counter（大本营告急）
  炮兵群 (L1) [Support] x20       有目标在打 → Support，否则 FirePrep（转移/就位）
```

师部自己的状态是 `Command` / `AllOut`（总攻条件满足后整师切 `AllOut`，哨位取消、全军压向敌方大本营）。
状态是「指挥链上报/下发」的显式字段：旅/团/营的状态由其下属营/连的接地情况汇总，连的执行逻辑读的是自己所在营/团的状态。

执行细节：

- **寻路**：每个目标格算一张反向 Dijkstra 距离场（每回合缓存复用）。敌方占格不可通行；
  踏入「已展开的敌方步兵的控制区」代价 ×2；紧挨敌军 2 格的格再加价（所以突击旅会贴着地图边缘绕开敌军正面）。
- **炮兵**：看得见的敌军离战线 ≥6 列 → 炮群前出到战线后 4 列；敌情近了退回 8 列；
  敌步兵贴到 2 格以内就向自己大本营方向后撤一格。
- **总攻**：我方剩余兵力 ≥3000 且可见敌军 ≤4 个连、且是我方 5 倍以上时，取消哨位、全军压向敌方大本营。
- **迷雾记忆**：记住最近 60 回合见过的敌军，用来判断大本营方向威胁。

## 成绩（2026-12-25，100 对 100，11 家 AI 两两各执蓝红 3 局，60 局涉及本 AI）

| 对手 | 胜-负-平 |
|---|---|
| ai-gemini | 0-3-3 |
| ai-hermes | 0-1-5 |
| ai-gpt | 0-1-5 |
| ai-claude | 0-0-6 |
| hard（合围歼灭） | 0-0-6 |
| recon | 3-0-3 |
| spearhead / medium / easy / dispersed | 6-0-0 全胜 |

总分 68%（27 胜 5 负 28 平），60 局里排第 2（第 1 是 ai-gemini 75%）。

## 已知短板

- 炮兵在敌方突击旅绕后时会被点名（对 hermes/gpt 的几局里炮群在第 900~1200 回合被打光）。
- 对 hermes / claude / hard / gpt / gemini 大量平局：物质上占优（有局 57 连对 8 连）但删不掉对方，
  总攻条件太保守（要到 5 倍兵力才触发），后期回合耗尽。
- 出招 ~3 ms/回合（Dijkstra 场为主），比其它 AI 慢一个量级。

复现：`cd rust && cargo run --release --example lab_tournament -- --games 3 --max-ticks 3000 --players ai-deepseek-1214,ai-hermes,ai-claude,ai-gpt,ai-gemini,hard,recon,medium,easy,spearhead,dispersed --focus ai-deepseek-1214`
