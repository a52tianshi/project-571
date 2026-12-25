# ai-doctrines：内置五个流派（含初级、中级）

| | |
|---|---|
| ID | `attrition`（= **初级 AI** `easy`）、`counter`（= **中级 AI** `medium`）、`spearhead`、`dispersed`、`balanced` |
| 来历 | 项目最早的 Go 版引擎自带的战术 AI，移植到 Rust 时与 Go 版同种子逐回合一致；之后数值规则改过很多次，这部分代码没有再动 |
| 代码 | [mod.rs](./mod.rs)（`engine` 的子模块，`World::run_faction_ai`） |

五个流派是**同一套打法、五组权重**（`doctrine_weights`）：

| ID | 名称 | 特点 |
|---|---|---|
| `spearhead` | 弱点突破 | 找敌军最薄的地段（`BREACH_*`）集中打穿 |
| `dispersed` | 严禁堆叠·扇形包抄 | 避免同格拥挤，两翼散开多路夹击 |
| `attrition` | 稳扎护炮·集火残血（初级） | 步兵贴着己方炮阵防守反击，优先收割残血 |
| `counter` | 机动防御·集火反击（中级） | 敌军逼近炮阵 12 格内（`COUNTER_HOLD_RADIUS`）前原地待命，炮兵专轰扎堆的格子（`COUNTER_DENSITY_BONUS`） |
| `balanced` | 均衡协同 | 兼顾阵线展开、残血集火与切后排 |

每回合：步兵给每个敌占格旁的空格（“攻击位”）打分（距离、敌方残血、是否敌炮、拥挤程度），分配后寻路过去发起近战；炮兵选射程内的目标格（残血、扎堆、威胁）炮击，没有目标就跟着步兵前移。

成绩见 [AI 目录](../README.md#现在谁强)：在现在的规则下 `spearhead` 55%、中级 29%、初级 8%、`balanced` 6%。它们不会主动守大本营，也不懂工事和展开。
