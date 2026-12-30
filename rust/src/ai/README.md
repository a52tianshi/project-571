# AI 目录

一个 AI 一个文件夹：`mod.rs` 是代码，`README.md` 写清楚它是谁写的、谁优化的、怎么打、成绩如何。所有 AI 都只能用迷雾下看得见的局面（`plan()` 传进来的 `World`），和你自己写的外部指挥官处境一样。

## 都有哪些（AI 档案）

每个 AI 的流派、思路，以及谁写的、谁优化的（agent + 模型版本 + 日期）。各自文件夹的 README 里有更细的打法和每一轮的成绩。

| 文件夹 / ID | 流派 | 思路 | 原作者（agent · 模型） | 优化记录（日期 · agent · 模型） |
|---|---|---|---|---|
| [ai-doctrines/](./ai-doctrines/) `attrition` `counter` `spearhead` `dispersed` | 内置四流派（稳扎护炮 attrition、机动防御 counter、弱点突破 spearhead、扇形包抄 dispersed） | 同一套打法、四组权重：找弱点突击 / 守炮 / 机动反击 / 分路包抄 | 项目最早的 Go 版引擎自带，后移植 Rust | **2026-12-29 第七轮 · Hermes Agent · deepseek/deepseek-v4.1-flash-1017**（counter 41% → 71%、spearhead 22% → 40%、dispersed 39% → 64%、attrition 16% → 28%） |
| [ai-encircle/](./ai-encircle/) `encircle` | 合围歼灭 | 主力在射程外整队后同步压上；抢敌格周围的攻击位自然形成包围；步炮协同，挖壕守家 + 偷袭 | Claude Code · Claude Opus 5.5（2026-12-21） | 2026-12-21～22 · Claude Code · Claude Opus 5.5（加工事、步炮协同、偷袭）；**2026-12-29 第七轮 · Hermes Agent · deepseek/deepseek-v4.1-flash-1017**（26% → 45%） |
| [ai-recon/](./ai-recon/) `recon` | 侦察集中 | 抽 1/15 步兵当侦察兵摸清敌军，全军集中打最薄的地段，留预备队守家 | Claude Code · Claude Opus 5.5（2026-12-22） | **2026-12-29 第七轮 · Hermes Agent · deepseek/deepseek-v4.1-flash-1017**（与合围同时换，30% → 30% 持平） |
| [ai-claude/](./ai-claude/) `ai-claude` | 竞价分配阵位（借鉴 ai-gpt 骨架） | 每 4 回合给每个连竞价分配任务格（攻击 / 支援 / 守备 / 推进 / 哨位）；近战逐连估算交换比；抄没人护的敌炮 | Claude Code 子代理 · Claude Opus 5.5（2026-12 擂台第一轮） | 擂台第一～五轮（2026-12-23～26）· Claude Code 子代理 · Claude Opus 5.5；2026-12-29 第六轮 · Claude Code 子代理 · Claude Opus 5.5——复核退步（43% → 34%），**没收**；**2026-12-29 第七轮 · Hermes Agent · deepseek/deepseek-v4.1-flash-1017**（51% → 55%）；**2026-12-30 公共骑兵队 · Claude Code · Claude Opus 5.6**（见下） |
| [ai-gpt/](./ai-gpt/) `ai-gpt` | 警戒线掩护机动兵团 | 前沿警戒线隔行占格拖慢接敌，后方阵位留补位纵深；炮兵反炮兵 + 集火扎堆；按实际进攻方向和工事估算合击 | Codex CLI · gpt-6.2-sol | 擂台第一～五轮 · Codex CLI · gpt-6.2-sol；**2026-12-29 第六轮 · Codex CLI（`codex exec`）· gpt-6.2-sol**；**2026-12-29 第七轮 · Hermes Agent · deepseek/deepseek-v4.1-flash-1017**（67% → 70%）；**2026-12-30 公共骑兵队 · Claude Code · Claude Opus 5.6**（见下） |
| [ai-gemini/](./ai-gemini/) `ai-gemini` | 雷达网 + 步炮一体重锤 + 局部推演 | 全幅零盲区侦察网；步炮同回合耦合（先集火残血敌炮再多路围攻）；关键交换克隆引擎推演 6 回合识破陷阱 | Antigravity CLI（`agy`）· Gemini 4 Carbon | 擂台第一～四轮 · agy · Gemini 4 Carbon；**2026-12-29 第六轮 · agy · Gemini Neon (Medium)**（agy 中途停了没写报告；留下的代码复核 45% → 88%，收下）；**2026-12-29 第七轮 · Hermes Agent · deepseek/deepseek-v4.1-flash-1017**（93% → 94%） |
| [ai-hermes/](./ai-hermes/) `ai-hermes` | 交换比门槛派（与 ai-gpt 同骨架） | 只打杀伤/损失比过 1.60 的仗；第六轮起低组织度的连后撤休整、骑兵当快步兵、残局撒网搜敌 | Hermes Agent（经 OpenRouter）· DeepSeek V4.1 Flash | 擂台第一～五轮 · Hermes Agent · DeepSeek V4.1 Flash；**2026-12-29 第六轮 · Hermes Agent · deepseek/deepseek-v4.1-flash-1017**；**2026-12-29 第七轮 · Hermes Agent · deepseek/deepseek-v4.1-flash-1017**（60% → 65%）；**2026-12-30 公共骑兵队 · Claude Code · Claude Opus 5.6**（见下） |
| [ai-指挥链/](./ai-指挥链/) `ai-指挥链` | 编队整编派（严格指挥链） | 师 → 团 → 营 → 连逐级下令、代码上杜绝越级；守备营刺猬环 + 隔行步兵旅 + 预备营 + 师属炮兵群 + 机动骑兵营（截击摸炮的敌人、袭击没人护的敌炮） | DeepSeek-V4.1-Flash（2026-12-14 起） | 2026-12-27～29 · Claude Code · Claude Opus 5.5（多次四家会诊：codex / agy / hermes 出主意）；**2026-12-29 第六轮 · Claude Code 子代理 · Claude Opus 5.5**（反炮兵改逐门、炮不再后撤丢工事、不给溃退连 / 运输队下令）；**2026-12-29 第七轮 · Hermes Agent · deepseek/deepseek-v4.1-flash-1017**（89% → 95%）；**2026-12-30 骑兵营 · Claude Code · Claude Opus 5.6**，会诊 codex / agy / Hermes（deepseek-v4.1-flash-1214）/ Claude 子代理（90% → 99%） |
| [ai-炮台/](./ai-炮台/) `ai-炮台` | 护卫炮团 + 骚扰队（用户出的打法） | 20 门炮两排一格一门、以逸待劳；护卫挡摸炮的步兵；多余步兵 3 连一组骚扰敌炮逼它挪窝，有被围风险就撤 | Claude Code · Claude Opus 5.5（2026-12-29，打法由用户提出） | **2026-12-29 第七轮 · Hermes Agent · deepseek/deepseek-v4.1-flash-1017**（69% → 84%） |
| [ai-守城/](./ai-守城/) `ai-守城` | 层层阻击·死守城区（战役守方专用，不进擂台） | 外围连阻击到寡不敌众就后撤 6 格再守；城里先站满中心格，伤亡大了从四周补 | Claude Code · Claude Opus 5.6（2026-12-30） | — |
| [ai-解围/](./ai-解围/) `ai-解围` | 收缩固守·援军打进去（孟良崮国军专用，草稿，不进擂台） | 被围部队收成两圈阵地挖工事；援军先抱团 8 小时再往里打 | Claude Code · Claude Opus 5.6（2026-12-30） | — |
| [ai-围歼/](./ai-围歼/) `ai-围歼` | 四面压缩·围点打援（孟良崮解放军专用，草稿，不进擂台） | 弱处先打，凑齐 3 个连一起上，打残的轮换；阻援部队挡援军 | Claude Code · Claude Opus 5.6（2026-12-30） | — |

ID 的旧名 `lab-claude` / `lab-gpt` / `lab-gemini` / `lab-hermes` 仍然认。初级 / 中级 / 高级三档难度已取消（2026-12-30），界面直接列全部 AI 的原名；旧档位 ID 仍然认，对应关系见 [AI](../../../docs/ai-opponent.md#三档难度已取消2026-12-30)。

**第六轮怎么做的（2026-12-29）**：规则大改（组织度、补给、骑兵、运输队）后，用户让各家模型各自优化自己的 AI。每家在自己的 git 工作区（`p571-lab-<名字>`）里只改自己的文件夹，用循环赛自测，涨分才留；收回后在主仓库编译、跑全量测试、重跑循环赛复核再合并。

**第七轮怎么做的（2026-12-29）**：用户让 Hermes 调用 DeepSeek 把所有 AI 简单适配新规则，保留原有风格：不给溃退的连和运输队下令、骑兵当快步兵、敌方运输队不算威胁、低组织度休整、交换比乘补给系数、残局主动收尾。主仓库复核：只换这一个 AI，对手固定为第六轮的其余 11 家，88 局（表里的百分比就是这个口径）。recon 与 encircle 共用战术层：recon 单独换是 28% → 25%，和 encircle 一起换则新旧都是 30%，按持平收下。

**骑兵队（2026-12-30 · Claude Code · Claude Opus 5.6）**：把 ai-指挥链 骑兵营的打法（截击摸炮的敌人、袭击没人护的敌炮、没事停在炮群后）做成公共模块 [cavalry.rs](./cavalry.rs)，包在原 AI 外面，只替换骑兵连的命令。11 家逐一试过（每次只改一家，对手一律原版，第一批 88 局），看着有涨的换没用过的种子再验：

| AI | 第一批（88 局） | 新种子（176 局） | 再验（352 局） | 结论 |
|---|---:|---:|---:|---|
| ai-claude | 35% → 43% | 35% → 47% | | 收 |
| ai-gpt | 63% → 66% | 53% → 66% | | 收 |
| ai-hermes | 40% → 48% | 44% → 47% | 44% → 51% | 收 |
| dispersed（只截击 + 袭炮） | 40% → 47% | 52% → 50% | | 不收，第一批是碰巧 |
| ai-gemini | 80% → 77% | | | 不收 |
| ai-炮台 | 87% → 84% | | | 不收 |
| counter / encircle / attrition / spearhead | 62 → 59 / 32 → 24 / 26 → 19 / 23 → 19 | | | 不收 |
| recon | 12% → 14% | | | 不收，在误差内 |

（这张表是载重规则改之前测的。）误差：88 局约 ±5 个百分点，176 局约 ±4，352 局约 ±3。

## 现在谁强

2026-12-30（ai-指挥链 有骑兵营，ai-claude / ai-gpt / ai-hermes 用公共骑兵队，其余为第七轮 AI；运输队 15、载重随兵力减少、骑兵溃退 1.5 倍速），新规则（组织度、补给、骑兵、运输队，见 [规则总览](../../../docs/rules.md) 4.5、4.6 节），100 档（每方 80 步兵 + 20 炮兵 + 4 骑兵 + 15 运输队），上限 7 天（2688 回合）。

**赛制：抢四。** 每两个 AI 打一个系列：一轮打两局主客场（各执一次蓝方），一轮打完有一方赢满 4 局就结束，否则再打一轮，所以比分可能是 4-0、4-2、5-1、5-3、4-4。平局不算胜场，最多打 8 轮（16 局）。赢下系列得 1 分，胜场一样多（含 4-4）各得 0.5 分。12 个 AI 共 66 个系列、314 局。

| 名次 | AI | 流派 | 系列赛积分 | 系列 胜-负-平 | 局 胜-负 |
|---:|---|---|---:|---:|---:|
| 1 | [ai-指挥链](./ai-指挥链/) | 编队整编派（严格指挥链） | 11 | 11-0-0 | 46-2 |
| 2 | [ai-炮台](./ai-炮台/) | 护卫炮团 + 骚扰队 | 10 | 10-1-0 | 42-6 |
| 3 | [ai-gemini](./ai-gemini/) | 雷达网 + 步炮一体重锤 + 局部推演 | 9 | 9-2-0 | 37-9 |
| 4 | [ai-gpt](./ai-gpt/) | 警戒线掩护机动兵团 | 7 | 7-4-0 | 31-22 |
| 5 | [counter](./ai-doctrines/) 机动防御 | 内置流派 | 7 | 7-4-0 | 30-22 |
| 6 | [ai-hermes](./ai-hermes/) | 交换比门槛派 | 6 | 6-5-0 | 29-29 |
| 7 | [dispersed](./ai-doctrines/) 扇形包抄 | 内置流派 | 5 | 5-6-0 | 25-31 |
| 8 | [ai-claude](./ai-claude/) | 竞价分配阵位 | 4 | 4-7-0 | 26-31 |
| 9 | [encircle](./ai-encircle/) | 合围歼灭 | 3 | 3-8-0 | 15-35 |
| 10 | [spearhead](./ai-doctrines/) 弱点突破 | 内置流派 | 2 | 2-9-0 | 11-39 |
| 11 | [attrition](./ai-doctrines/) 稳扎护炮 | 内置流派 | 1 | 1-10-0 | 11-41 |
| 12 | [recon](./ai-recon/) | 侦察集中 | 1 | 1-10-0 | 4-40 |

两两比分（行对列，胜场-胜场；括号里是平局数）：

| | ai-指挥链 | ai-炮台 | ai-gemini | ai-gpt | counter | ai-hermes | dispersed | ai-claude | encircle | spearhead | attrition | recon |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| ai-指挥链 | · | 5-1 | 4-0 | 4-0 | 5-1 | 4-0 | 4-0 | 4-0 | 4-0 | 4-0 | 4-0 | 4-0 |
| ai-炮台 | 1-5 | · | 4-0 | 4-0 | 4-0 | 4-0 | 4-0 | 5-1 | 4-0 | 4-0（平2）| 4-0（平4）| 4-0 |
| ai-gemini | 0-4 | 0-4 | · | 5-1 | 4-0 | 4-0 | 4-0 | 4-0 | 4-0 | 4-0 | 4-0 | 4-0 |
| ai-gpt | 0-4 | 0-4 | 1-5 | · | 4-0 | 2-4 | 4-0 | 4-3（平1）| 4-0 | 4-0 | 4-2 | 4-0 |
| counter | 1-5 | 0-4 | 0-4 | 0-4 | · | 4-0 | 4-2 | 4-2 | 5-1 | 4-0 | 4-0 | 4-0 |
| ai-hermes | 0-4 | 0-4 | 0-4 | 4-2 | 0-4 | · | 2-4 | 5-1 | 4-0 | 5-3 | 5-3 | 4-0 |
| dispersed | 0-4 | 0-4 | 0-4 | 0-4 | 2-4 | 4-2 | · | 5-3 | 2-4 | 4-0 | 4-2 | 4-0 |
| ai-claude | 0-4 | 1-5 | 0-4 | 3-4（平1）| 2-4 | 1-5 | 3-5 | · | 4-0 | 4-0 | 4-0 | 4-0 |
| encircle | 0-4 | 0-4 | 0-4 | 0-4 | 1-5 | 0-4 | 4-2 | 0-4 | · | 2-4 | 4-0 | 4-0 |
| spearhead | 0-4 | 0-4（平2）| 0-4 | 0-4 | 0-4 | 3-5 | 0-4 | 0-4 | 4-2 | · | 0-4 | 4-0 |
| attrition | 0-4 | 0-4（平4）| 0-4 | 2-4 | 0-4 | 3-5 | 2-4 | 0-4 | 0-4 | 4-0 | · | 0-4 |
| recon | 0-4 | 0-4 | 0-4 | 0-4 | 0-4 | 0-4 | 0-4 | 0-4 | 0-4 | 0-4 | 4-0 | · |

要点：
- **ai-指挥链** 11 个系列全胜，只丢 2 局（ai-炮台、counter 各一局）。
- **ai-炮台** 只输给指挥链；**ai-gemini** 只输给前两名。
- **ai-gpt** 和 **counter** 同分，按局数差排，直接对话是 ai-gpt 4-0 赢。
- 中下游互相克制，每次重排都会动一两位（比如 ai-claude 在载重规则改之前那次排第 6，这次第 8），单看名次不如看上面「骑兵队」里的大样本对比。
- 旧规则（没有组织度和补给）下的历史成绩见各 AI 文件夹的 README。

复现：`cd rust && cargo run --release --example lab_tournament -- --first-to 4 --players ai-指挥链,ai-gpt,ai-hermes,ai-gemini,ai-claude,ai-炮台,spearhead,encircle,recon,counter,dispersed,attrition`（老的固定局数赛制把 `--first-to 4` 换成 `--games 3`）

## 代码怎么组织

- 每个 AI 对外只有一个类型（实现 `plan(&mut self, w: &World, me: Faction) -> Vec<Order>`）和 `ID` / `NAME` 常量，在 [`arena.rs`](../arena.rs) 的 `Brain` 里登记，`p571-bot --doctrine <ID>` 就能用。
- [ai-doctrines/](./ai-doctrines/) 例外：它是引擎的子模块（`engine.rs` 里 `#[path]` 引进来），直接读写 `World` 的内部状态；引擎自己跑 AI 对 AI 时也用它。
- 写新 AI：照 [ai-gpt/mod.rs](./ai-gpt/mod.rs) 的样子新建一个文件夹，在 [mod.rs](./mod.rs) 加一行 `#[path]`，在 `arena.rs` 的 `Brain`、`all_builtin_ais`、`brain_by_id` 各登记一行。不想改仓库也可以：用任何语言写外部指挥官，按 [对战协议](../../../docs/protocol.md) 连进来。
