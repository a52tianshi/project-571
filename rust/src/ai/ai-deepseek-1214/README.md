# ai-deepseek-1214（DeepSeek-V4.1-Flash-1214）

编队整编派独立实现，复用 0 行其它 AI 的代码。源码 `mod.rs`。

## 编制（80 步 + 20 炮）
- 守备营 8 步（大本营 2 叠 + 6 邻格刺猬环）
- 一团~四团：各 步 12 + 炮 3 = 3 个营 × (4 步 + 1 炮)
- 侦察一营 / 二营：各 3 步（线前 6 列，敌进 6 格退回本行线后 2 列，不突入）
- 预备营 18 步（补哨位 / 侧击 / 反冲击）
- 炮兵群 炮 8（集中使用；团属 12 门按编制挂在营下）

## 指挥链 / 状态机
师 → 守备营 / 一~四团 → 各 3 营 / 侦察一·二营 / 预备营 / 炮兵群。
状态：指挥、总攻、守备、固守、接敌、整补、反击、侦察、预备、增援、反冲击、炮火准备、炮火支援。
每 64 回合换编（refresh_org）；步兵 <45 连隔行守、<30 连三行 1 连（整编）。
`DS_CHAIN_FILE=<路径>` 每 8 回合导出 `chain_report(w)`（中文状态 + 步/炮 活-编 + 锚点），
回放 HTML 侧栏与桌面客户端侧栏（读 `<复盘>.chain.txt`）显示。

## 成绩（11 家两两，每对每边 7 局 = 140 局）
当前 v7：68%（73-24-43）—— gpt 0-13-1、gemini 3-11-0、claude/recon/hermes 0-0-14、hard 及内置 4 家 14-0-0。
历史最高 v5：80%（93-8-39）。详见 `design.html` 的对比表。

## 复现
```
cd rust
cargo run --release --example lab_tournament -- --games 7 --max-ticks 3000 \
  --players ai-deepseek-1214,ai-hermes,ai-claude,ai-gpt,ai-gemini,hard,recon,medium,easy,spearhead,dispersed \
  --focus ai-deepseek-1214
```
