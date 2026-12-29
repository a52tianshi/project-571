# AI 目录

一个 AI 一个文件夹：`mod.rs` 是代码，`README.md` 写清楚它是谁写的、谁优化的、怎么打、成绩如何。所有 AI 都只能用迷雾下看得见的局面（`plan()` 传进来的 `World`），和你自己写的外部指挥官处境一样。

## 都有哪些（AI 档案）

每个 AI 的流派、思路，以及谁写的、谁优化的（agent + 模型版本 + 日期）。各自文件夹的 README 里有更细的打法和每一轮的成绩。

| 文件夹 / ID | 流派 | 思路 | 原作者（agent · 模型） | 优化记录（日期 · agent · 模型） |
|---|---|---|---|---|
| [ai-doctrines/](./ai-doctrines/) `easy` `medium` `spearhead` `dispersed` `attrition` `counter` | 内置四流派（初级 = 稳扎护炮 attrition、中级 = 机动防御 counter、弱点突破 spearhead、扇形包抄 dispersed） | 同一套打法、四组权重：找弱点突击 / 守炮 / 机动反击 / 分路包抄 | 项目最早的 Go 版引擎自带，后移植 Rust | 之后没再改（2026-12-29 只做了编译所需改动） |
| [ai-encircle/](./ai-encircle/) `hard` | 合围歼灭（高级 AI） | 主力在射程外整队后同步压上；抢敌格周围的攻击位自然形成包围；步炮协同，挖壕守家 + 偷袭 | Claude Code · Claude Opus 5.5（2026-12-21） | 2026-12-21～22 · Claude Code · Claude Opus 5.5（加工事、步炮协同、偷袭） |
| [ai-recon/](./ai-recon/) `recon` | 侦察集中 | 抽 1/15 步兵当侦察兵摸清敌军，全军集中打最薄的地段，留预备队守家 | Claude Code · Claude Opus 5.5（2026-12-22） | — |
| [ai-claude/](./ai-claude/) `ai-claude` | 竞价分配阵位（借鉴 ai-gpt 骨架） | 每 4 回合给每个连竞价分配任务格（攻击 / 支援 / 守备 / 推进 / 哨位）；近战逐连估算交换比；抄没人护的敌炮 | Claude Code 子代理 · Claude Opus 5.5（2026-12 擂台第一轮） | 擂台第一～五轮（2026-12-23～26）· Claude Code 子代理 · Claude Opus 5.5；2026-12-29 第六轮 · Claude Code 子代理 · Claude Opus 5.5——复核退步（43% → 34%），**没收**，仍是第五轮版本 |
| [ai-gpt/](./ai-gpt/) `ai-gpt` | 警戒线掩护机动兵团 | 前沿警戒线隔行占格拖慢接敌，后方阵位留补位纵深；炮兵反炮兵 + 集火扎堆；按实际进攻方向和工事估算合击 | Codex CLI · gpt-6.2-sol | 擂台第一～五轮 · Codex CLI · gpt-6.2-sol；**2026-12-29 第六轮 · Codex CLI（`codex exec`）· gpt-6.2-sol** |
| [ai-gemini/](./ai-gemini/) `ai-gemini` | 雷达网 + 步炮一体重锤 + 局部推演 | 全幅零盲区侦察网；步炮同回合耦合（先集火残血敌炮再多路围攻）；关键交换克隆引擎推演 6 回合识破陷阱 | Antigravity CLI（`agy`）· Gemini 4 Carbon | 擂台第一～四轮 · agy · Gemini 4 Carbon；2026-12-29 第六轮 · agy · Gemini Neon (Medium)（本轮结果未收回，见下） |
| [ai-hermes/](./ai-hermes/) `ai-hermes` | 交换比门槛派（与 ai-gpt 同骨架） | 只打杀伤/损失比过 1.60 的仗；第六轮起低组织度的连后撤休整、骑兵当快步兵、残局撒网搜敌 | Hermes Agent（经 OpenRouter）· DeepSeek V4.1 Flash | 擂台第一～五轮 · Hermes Agent · DeepSeek V4.1 Flash；**2026-12-29 第六轮 · Hermes Agent · deepseek/deepseek-v4.1-flash-1017** |
| [ai-指挥链/](./ai-指挥链/) `ai-指挥链` | 编队整编派（严格指挥链） | 师 → 团 → 营 → 连逐级下令、代码上杜绝越级；守备营刺猬环 + 隔行步兵旅 + 预备营 + 师属炮兵群 | DeepSeek-V4.1-Flash（2026-12-14 起） | 2026-12-27～29 · Claude Code · Claude Opus 5.5（多次四家会诊：codex / agy / hermes 出主意）；**2026-12-29 第六轮 · Claude Code 子代理 · Claude Opus 5.5**（反炮兵改逐门、炮不再后撤丢工事、不给溃退连 / 运输队下令） |
| [ai-炮台/](./ai-炮台/) `ai-炮台` | 护卫炮团 + 骚扰队（用户出的打法） | 20 门炮两排一格一门、以逸待劳；护卫挡摸炮的步兵；多余步兵 3 连一组骚扰敌炮逼它挪窝，有被围风险就撤 | Claude Code · Claude Opus 5.5（2026-12-29，打法由用户提出） | — |

ID 的旧名 `lab-claude` / `lab-gpt` / `lab-gemini` / `lab-hermes` 仍然认。界面下拉框只列初级 / 中级 / 高级三档，其它 AI 用 ID 选。

**第六轮怎么做的（2026-12-29）**：规则大改（组织度、补给、骑兵、运输队）后，用户让各家模型各自优化自己的 AI。每家在自己的 git 工作区（`p571-lab-<名字>`）里只改自己的文件夹，用循环赛自测，涨分才留；收回后在主仓库编译、跑全量测试、重跑循环赛复核再合并。

## 现在谁强

2026-12-29，新规则（组织度、补给、骑兵、运输队，见 [规则总览](../../../docs/rules.md) 4.5、4.6 节），100 档（每方 80 步兵 + 20 炮兵 + 4 骑兵 + 20 运输队），12 个 AI 两两各执蓝红 3 局，共 396 局，回合上限 3000：

| 名次 | AI | 流派 | 得分率 | 胜-负-平 | 其中攻占大本营 | 出招 ms/回合 |
|---:|---|---|---:|---:|---:|---:|
| 1 | [ai-指挥链](./ai-指挥链/) | 编队整编派（严格指挥链） | 95% | 63-3-0 | 32 | 1.71 |
| 2 | [ai-炮台](./ai-炮台/) | 护卫炮团 + 骚扰队 | 75% | 41-8-17 | 16 | 1.91 |
| 3 | [ai-gemini](./ai-gemini/) | 雷达网 + 步炮一体重锤 + 局部推演 | 72% | 47-18-1 | 33 | 1.31 |
| 4 | [ai-gpt](./ai-gpt/) | 警戒线掩护机动兵团 | 71% | 46-18-2 | 42 | 0.46 |
| 5 | [ai-hermes](./ai-hermes/) | 交换比门槛派 | 64% | 42-24-0 | 37 | 0.45 |
| 6 | [ai-claude](./ai-claude/) | 竞价分配阵位 | 53% | 34-30-2 | 25 | 0.59 |
| 7 | [dispersed](./ai-doctrines/) 扇形包抄 | 内置流派 | 42% | 28-38-0 | 3 | 0.81 |
| 8 | [medium](./ai-doctrines/) 中级 = 机动防御 | 内置流派 | 40% | 26-39-1 | 1 | 0.73 |
| 9 | [recon](./ai-recon/) 侦察集中 | 侦察集中 | 28% | 14-43-9 | 2 | 0.62 |
| 10 | [hard](./ai-encircle/) 高级 = 合围歼灭 | 合围歼灭 | 25% | 12-45-9 | 2 | 0.44 |
| 11 | [spearhead](./ai-doctrines/) 弱点突破 | 内置流派 | 20% | 13-52-1 | 2 | 0.76 |
| 12 | [easy](./ai-doctrines/) 初级 = 稳扎护炮 | 内置流派 | 14% | 7-55-4 | 0 | 0.72 |

整体：平均 1103 回合分胜负；攻占大本营 195 局、全歼 178 局、打满 23 局。每局平均溃退 438 次、投降 34 个连（占战损 23%）；步兵平均补给 77%、炮兵 68%，补给不到一半的时间占 15.6%；每局平均打掉 11 支运输队。

要点：
- 第六轮各家按新规则优化后收下了 ai-指挥链（同一阵容里 39% → 97%）、ai-gpt（48% → 69%）、ai-hermes（42% → 48%）。ai-claude 第六轮新版复核退步，没收；ai-gemini 第六轮结果还没收回。
- 内置的三档难度和实力对不上：高级（hard）现在排在中级（medium）后面。之后可以按这张表重新挑三档。
- 旧规则（没有组织度和补给）下的历史成绩见各 AI 文件夹的 README。

复现：`cd rust && cargo run --release --example lab_tournament -- --games 3 --max-ticks 3000 --players ai-指挥链,ai-gpt,ai-hermes,ai-gemini,ai-claude,ai-炮台,spearhead,hard,recon,medium,dispersed,easy`

## 代码怎么组织

- 每个 AI 对外只有一个类型（实现 `plan(&mut self, w: &World, me: Faction) -> Vec<Order>`）和 `ID` / `NAME` 常量，在 [`arena.rs`](../arena.rs) 的 `Brain` 里登记，`p571-bot --doctrine <ID>` 就能用。
- [ai-doctrines/](./ai-doctrines/) 例外：它是引擎的子模块（`engine.rs` 里 `#[path]` 引进来），直接读写 `World` 的内部状态；引擎自己跑 AI 对 AI 时也用它。
- 写新 AI：照 [ai-gpt/mod.rs](./ai-gpt/mod.rs) 的样子新建一个文件夹，在 [mod.rs](./mod.rs) 加一行 `#[path]`，在 `arena.rs` 的 `Brain`、`all_builtin_ais`、`brain_by_id` 各登记一行。不想改仓库也可以：用任何语言写外部指挥官，按 [对战协议](../../../docs/protocol.md) 连进来。
