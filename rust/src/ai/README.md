# AI 目录

一个 AI 一个文件夹：`mod.rs` 是代码，`README.md` 写清楚它是谁写的、怎么打、成绩如何。所有 AI 都只能用迷雾下看得见的局面（`plan()` 传进来的 `World`），和你自己写的外部指挥官处境一样。

## 都有哪些

| 文件夹 | ID（命令行 `--doctrine` / 房间座位） | 界面上叫 | 是什么 |
|---|---|---|---|
| [ai-doctrines/](./ai-doctrines/) | `easy` `medium` `spearhead` `dispersed` `attrition` `counter` `balanced` | **初级 AI**（= `attrition`）、**中级 AI**（= `counter`） | 引擎自带的五个流派，同一套打法、五组权重 |
| [ai-encircle/](./ai-encircle/) | `hard` / `encircle` | **高级 AI** | 合围歼灭：同步接敌、凑方向围攻、步炮协同，挖壕守家 + 偷袭 |
| [ai-recon/](./ai-recon/) | `recon` | 侦察集中 | 先派侦察兵摸清敌军，再全军打最薄的地段 |
| [ai-cqline/](./ai-cqline/) | `cqline` | cq战线 | 三三制编成，正面一格一连挖满死守，两翼绕到敌方大本营背后一起冲 |
| [ai-claude/](./ai-claude/) | `ai-claude` | ai-claude（Claude Opus 5.5） | 擂台选手 |
| [ai-gpt/](./ai-gpt/) | `ai-gpt` | ai-gpt（gpt-6.2-sol） | 擂台选手 |
| [ai-gemini/](./ai-gemini/) | `ai-gemini` | ai-gemini（Gemini 4 Carbon） | 擂台选手 |
| [ai-hermes/](./ai-hermes/) | `ai-hermes` | ai-hermes（DeepSeek V4.1 Flash） | 擂台选手 |

擂台选手的旧 ID `lab-claude` / `lab-gpt` / `lab-gemini` / `lab-hermes` 仍然认。界面下拉框只列初级 / 中级 / 高级三档，其它 AI 用 ID 选。

## 现在谁强

2026-12-25，100 对 100，全部 AI 两两各执蓝红 3 局（396 局），回合上限 3000，规则含展开与“近战每个连用自己的攻防”：

| 名次 | AI | 写它的模型 | 得分率 | 胜-负-平 | 其中攻占大本营 | 出招 ms/回合 |
|---:|---|---|---:|---:|---:|---:|
| 1 | [ai-hermes](./ai-hermes/) | DeepSeek V4.1 Flash | 87% | 52-3-11 | 47 | 0.26 |
| 2 | [ai-claude](./ai-claude/) | Claude Opus 5.5 | 84% | 53-8-5 | 52 | 0.54 |
| 3 | [ai-gpt](./ai-gpt/) | gpt-6.2-sol | 84% | 50-5-11 | 1 | 0.31 |
| 4 | [ai-gemini](./ai-gemini/) | Gemini 4 Carbon | 83% | 53-10-3 | 41 | 2.06 |
| 5 | [cqline](./ai-cqline/) cq战线 | Claude Opus 5.5 | 63% | 34-17-15 | 34 | 0.16 |
| 6 | [spearhead](./ai-doctrines/) 弱点突破 | （内置流派） | 55% | 36-30-0 | 12 | 0.39 |
| 7 | [hard](./ai-encircle/) 高级 = 合围歼灭 | Claude Opus 5.5 | 42% | 25-35-6 | 2 | 0.36 |
| 8 | [recon](./ai-recon/) 侦察集中 | Claude Opus 5.5 | 37% | 20-37-9 | 1 | 0.47 |
| 9 | [medium](./ai-doctrines/) 中级 = 机动防御 | （内置流派） | 29% | 19-47-0 | 2 | 0.28 |
| 10 | [dispersed](./ai-doctrines/) 扇形包抄 | （内置流派） | 23% | 15-51-0 | 3 | 0.31 |
| 11 | [easy](./ai-doctrines/) 初级 = 稳扎护炮 | （内置流派） | 8% | 5-61-0 | 1 | 0.31 |
| 12 | [balanced](./ai-doctrines/) 均衡协同 | （内置流派） | 6% | 4-62-0 | 1 | 0.30 |

三档难度的顺序已经和实力对不上：高级（合围歼灭）现在打不过内置流派里的弱点突破，初级（稳扎护炮）也比中级弱很多但不是最弱。之后可以按这张表重新挑三档。

复现：`cd rust && cargo run --release --example lab_tournament -- --games 3 --max-ticks 3000 --players ai-hermes,ai-claude,ai-gpt,ai-gemini,cqline,hard,recon,medium,easy,spearhead,dispersed,balanced`

## 代码怎么组织

- 每个 AI 对外只有一个类型（实现 `plan(&mut self, w: &World, me: Faction) -> Vec<Order>`）和 `ID` / `NAME` 常量，在 [`arena.rs`](../arena.rs) 的 `Brain` 里登记，`p571-bot --doctrine <ID>` 就能用。
- [ai-doctrines/](./ai-doctrines/) 例外：它是引擎的子模块（`engine.rs` 里 `#[path]` 引进来），直接读写 `World` 的内部状态；引擎自己跑 AI 对 AI 时也用它。
- 写新 AI：照 [ai-gpt/mod.rs](./ai-gpt/mod.rs) 的样子新建一个文件夹，在 [mod.rs](./mod.rs) 加一行 `#[path]`，在 `arena.rs` 的 `Brain`、`all_builtin_ais`、`brain_by_id` 各登记一行。不想改仓库也可以：用任何语言写外部指挥官，按 [对战协议](../../../docs/protocol.md) 连进来。
