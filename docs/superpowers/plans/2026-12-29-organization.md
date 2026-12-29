# 组织度系统 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 给每个连加钢铁雄心式的组织度：挨打掉组织度，归零由引擎接管溃退，被围投降。

**Architecture:**
- 组织度存在 `Unit.morale`，溃退状态存在 `World.routing`。
- `World::advance` 在近战结算后、清点阵亡前，统一按本回合兵力损失扣组织度、处理恢复和溃退触发。
- 每回合 AI 下完令后由 `update_routing` 给溃退的连重算撤退路线、处理归队和投降。
- 协议、录像、桌面观战加 `org` 和 `routing` 两个可选字段。

**Tech Stack:** Rust（`rust/`），prost 协议（`proto/p571.proto` → `scripts/gen-proto.sh` 生成 `src/pb.rs`），egui 桌面观战（feature `desktop`）。

**Spec:** `docs/superpowers/specs/2026-12-29-organization-design.md`

## Global Constraints

> **刻度已改（见设计文档顶部说明）**：上限用 `tpl(kind).max_morale`（步兵 20、炮兵 10）/ `org_max(kind)`，伤害 1:1，门槛与恢复按 `*_FRAC` 比例。Task 3 起凡是写 `ORG_MAX` 的地方，改用 `org_max(kind)`。

- 不改任何旧 AI（`rust/src/ai/**` 一行不动）；不给 `Unit` 加字段、不改字段名。
- 没有开关：组织度永远生效。
- 常量（`rust/src/engine.rs`，全部 `pub const`）：
  - `ORG_MAX: f64 = 100.0`
  - `ORG_DMG_RATIO: f64 = 5.0`
  - `ORG_REGAIN: f64 = 1.5`（行军中减半）
  - `ORG_ATTACK_MIN: f64 = 30.0`
  - `ORG_RALLY: f64 = 30.0`
  - `ROUT_RETURN_FIRE: f64 = 0.5`
  - `ROUT_SAFE: i32 = 4`
  - `ROUT_SEARCH: i32 = 10`
- 判定用引擎全知信息，不看迷雾。
- 提交信息用中文，结尾带 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`。不 push。
- 测试命令都在 `rust/` 下运行：`cargo test --release`。

## Review Focus

1. **兵力打光和溃退同一回合发生**：只算阵亡，不算溃退或投降。由 Task 2 的 `destroyed_unit_is_not_counted_as_rout` 测试。
2. **溃退的连正在被近战围攻**：它也必须能挪走，不能因为 `engaged` 被钉死。由 Task 2 的 `routing_unit_moves_even_when_attacked` 测试。
3. **外部指挥官（`p571-bot`）还原世界**：组织度和溃退状态要跟着协议传过去，AI 才不会以为溃退的连能用。由 Task 3 的 `observation_deltas_roundtrip_even_when_ticks_are_skipped` 扩展测试。
4. **旧录像（协议 2）**：读进来时组织度按满值显示，不报错。由 Task 3 的 `old_frame_without_org_defaults_full` 测试。
5. **地图边缘的连溃退**：撤退搜索不能越界，也不能 panic。由 Task 2 的 `rout_at_map_edge_does_not_panic` 测试。

---

### Task 1: 组织度伤害、恢复、低组织度不能进攻

**Files:**
- Modify: `rust/src/engine.rs`（常量放在 `ATTACKER_LOSS_FACTOR` 附近；`advance` 约第 1680 行；`resolve_melee_combats` 收集 clash 约第 2083 行）
- Create: `rust/tests/org.rs`
- Modify: 现有多回合连续交战的测试（预计有 `rust/tests/melee.rs::attacker_pays_one_and_a_half`，以 Step 6 实际失败的为准）

**Interfaces:**
- Produces:
  - 上面列出的常量（全部 `pub`）；
  - `fn apply_org(&mut self, before: &[f64])`：私有，在 `advance` 中调用；
  - 组织度 = `Unit.morale`，开局 `ORG_MAX`。

- [ ] **Step 1：在 `rust/tests/org.rs` 写失败的测试**

  测试场景照 `tests/melee.rs` 的 `duel()`、`unit()`、`attack()` 写法（`disable_variance = true`、`ai_external = true`）。

  - `org_drops_five_times_strength_loss`：
    - 蓝 b 在 (40,30)，近战进攻红 r 在 (41,30)，`advance()` 一次。
    - 断言两个连都满足：`(100 - morale) - 5*(100 - strength)` 的绝对值 < 1e-9。
  - `bombarded_unit_loses_org_too`：
    - 红炮在距离 5 格处，`Order { bombard: Some(蓝连位置) }`，`advance()` 一次。
    - 断言蓝连满足同样的式子。
  - `org_recovers_when_idle_and_half_when_marching`：
    - 两个远离敌军的蓝连，`morale` 都设为 50。一个原地不动，一个下 `move_to`，指向远处。
    - `advance()` 一次后断言：不动的那个是 51.5，行军的那个是 50.75。
    - 再把不动的设为 99.5，`advance()` 后断言封顶为 100。
  - `low_org_cannot_start_attack`：
    - 蓝 b 的 `morale = 29.0`，下进攻相邻红 r 的命令，`advance()` 一次。
    - 断言 r 的兵力仍为 100，b 的位置不变。

- [ ] **Step 2：跑测试，确认失败**

  命令：`cargo test --release --test org`

  预期：四个测试都失败（组织度不变，或者 29 的连照样进攻了）。

- [ ] **Step 3：实现**
  - 加常量。
  - `apply_org(&mut self, before: &[f64])`：对每个兵力仍大于 0 的连，`loss = before[i] - strength`。
    - `loss > 0`：`morale = max(0, morale - loss * ORG_DMG_RATIO)`；
    - `loss == 0`：恢复，`path` 为空时加 `ORG_REGAIN`，否则加 `ORG_REGAIN / 2`，封顶 `ORG_MAX`。
  - 在 `advance` 里，近战结算之后、`fought` 计算之后、`prune_destroyed_units` 之前调用 `apply_org(&before)`。`before` 已经存在，直接用。
  - 在 `resolve_melee_combats` 收集 clash 时，跳过 `morale < ORG_ATTACK_MIN` 的连：不进 clash，也不标 `engaged`。

- [ ] **Step 4：跑新测试，确认通过**

  命令：`cargo test --release --test org`

  预期：4 个测试都通过。

- [ ] **Step 5：跑全量测试**

  命令：`cargo test --release`

  记下失败的测试。预期失败的都是连续打很多回合、校验兵力损失公式的测试，组织度会在中途掉到 30 以下，进攻就停了。

- [ ] **Step 6：修复 Step 5 里失败的旧测试**

  - 修法：在测试的回合循环里，每回合 `advance()` 之前把参战连的 `morale` 重新设为 `ORG_MAX`。测试本来是验证伤害公式的，这样改不改变它要验证的东西。
  - 只改测试，不改引擎。
  - 如果有失败的测试不属于「多回合连续交战」这一类，停下来报告，不要硬改。

- [ ] **Step 7：再跑全量测试，确认全部通过，然后提交**

  ```bash
  cargo test --release
  git add rust/src/engine.rs rust/tests/
  git commit -m "组织度：挨打按兵力损失 ×5 掉组织度，不交战时恢复，低于 30 不能进攻"
  ```

---

### Task 2: 溃退与投降

**Files:**
- Modify: `rust/src/engine.rs`
  - `World` 结构体和它的两个构造点（`new_scaled_seeded`、`from_units`）；
  - `apply_orders`；
  - `resolve_ranged_bombardments` 选射手的循环；
  - `resolve_melee_combats` 守方反击 `def_fire`；
  - `resolve_movement`；
  - `prune_destroyed_units`；
  - `advance`。
- Modify: `rust/tests/org.rs`

**Interfaces:**
- Consumes：Task 1 的常量和 `apply_org`。
- Produces：
  - `pub routing: HashSet<String>`：`World` 字段，存溃退中的连的 id；
  - `pub fn is_routing(&self, id: &str) -> bool`；
  - 统计用 `pub` 字段：`pub routs: [i32; 2]`（每方溃退次数，下标 0 = 蓝）、`pub surrendered: [i32; 2]`（每方投降连数）、`pub rout_strength_sum: [f64; 2]`（溃退那一刻的兵力之和）；
  - `fn rout_path(&self, i: usize) -> Option<Vec<Axial>>`：私有。返回撤退路线（不含起点），`None` 表示被围。路线已经安全时返回 `Some(vec![])`；
  - `fn update_routing(&mut self)`：私有。

- [ ] **Step 1：在 `rust/tests/org.rs` 写失败的测试**
  - `zero_org_routes_away_from_enemy`：
    - 蓝 b 在 (40,30)，`morale = 1`；红 r 在 (41,30) 进攻 b，`advance()` 一次。
    - 断言：`w.is_routing("b")`；`w.routs[0] == 1`；b 的路线最后一格离 r 的距离大于 `ROUT_SAFE`（「4 格内没有敌军」的意思是最近的敌军在 5 格以外）。
  - `routing_unit_rejects_orders`：接上一个场景，给 b 下 `hold`，断言 `apply_orders` 返回的拒绝说明里有一条含「溃退」。
  - `routing_unit_moves_even_when_attacked`：
    - b 溃退后，r 每回合继续进攻 b 所在格，连续 `advance()` 6 回合。
    - 断言：b 已经离开起始格，或者已经被歼灭；不能 6 回合都钉在原地。
  - `routing_artillery_stops_firing`：
    - 红炮 `morale = 0`，手动塞进 `w.routing`，旁边 5 格有蓝连。`advance()` 一次。
    - 断言蓝连兵力仍为 100。
  - `encircled_routing_unit_surrenders`：
    - 蓝 b 在 (40,30)，`morale = 1`。六个邻格各放一个红连，其中一个进攻 b。`advance()` 一次。
    - 断言：b 已经不在 `units` 里；`w.surrendered[0] == 1`；`w.logs` 里有一条含「投降」。
  - `rallies_when_safe`（`update_routing` 在 `apply_org` 之前执行，所以判断归队时看的是上一回合结束时的组织度）：
    - 远离所有敌军的蓝连 c1，`morale = 30`，放进 `routing`，`advance()` 一次。断言 `!is_routing("c1")`，并且路线为空。
    - 另一个远离敌军的蓝连 c2，`morale = 29`，放进 `routing`，`advance()` 一次。断言仍在溃退。
  - `destroyed_unit_is_not_counted_as_rout`：
    - 蓝连兵力 0.1、`morale = 1`，被红连进攻打光。
    - 断言 `w.routs[0] == 0`，`w.surrendered[0] == 0`，`w.blue_lost == 1`。
  - `rout_at_map_edge_does_not_panic`：
    - 蓝连在 (0,0)，`morale = 1`，红连在 (1,0) 进攻它，`advance()` 3 回合。
    - 断言没有 panic，并且 b 要么在溃退，要么已经投降。

- [ ] **Step 2：跑测试，确认失败**

  命令：`cargo test --release --test org`

  预期：新测试编译失败（`is_routing`、`routs` 等不存在）。

- [ ] **Step 3：实现 `rout_path`**

  按下面的规则做广度优先搜索：

  ```text
  起点 = 这个连的位置。
  一格可走：在地图内、没有敌军，并且不挨着敌军。
  例外：起点的六个邻格只要求没有敌军，挨着敌军也能走（第一步除外）。
  搜索深度不超过 ROUT_SEARCH。
  目标格：ROUT_SAFE 格内没有敌军（起点本身满足就返回 Some(vec![])）。
  同一层里有多个目标格时，选离己方 headquarters(cols, rows, faction) 最近的；还相同就按格子序号取小的，保证结果确定。
  找到目标就回溯出路线；搜完都没找到返回 None。
  ```

  性能：只对溃退的连调用。先把敌军位置按格子标进一个 `Vec<bool>`，判断「挨着敌军」时直接查表；「ROUT_SAFE 格内有没有敌军」用一次多源广度优先搜索算出到最近敌军的距离图，每回合只算一次，所有溃退的连共用。

- [ ] **Step 4：实现溃退流程**
  - **触发**：`apply_org` 之后，对兵力仍大于 0、`morale <= 0`、并且不在 `routing` 里的连：
    - 加入 `routing`；
    - `routs[side] += 1`；
    - `rout_strength_sum[side] += strength`；
    - 调用 `rout_path`：
      - 返回 `None`：投降。`strength = 0`，`surrendered[side] += 1`，并把它记进一个本回合的投降集合；
      - 返回路线：设为它的 `path`，清掉 `bombard_target`，`move_progress = 0`。
  - **`update_routing`**：在 `advance` 里 AI 下令之后、`check_ranged_standoff` 之前调用。对 `routing` 里每个还活着的连：
    - 满足 `morale >= ORG_RALLY`，并且 `ROUT_SAFE` 格内没有敌军：移出 `routing`，清空路线，原地待命；
    - 否则重新调用 `rout_path`：返回 `None` 就投降（同上）；返回路线就覆盖 `path`。
  - **清点阵亡**：`prune_destroyed_units` 里，在投降集合里的连日志写「【蓝方投降】{name} 在 ({c},{r}) 被围投降！」（红方同理），不写「覆没」；战损照常计数。已经阵亡或投降的连也要从 `routing` 里移除。
  - **不听指挥**：`apply_orders` 里，`is_routing` 的连拒收命令，说明写 `"{id}：溃退中，不听指挥"`。
  - **不开火**：`resolve_ranged_bombardments` 选射手时，跳过溃退中的连（炮兵和步兵直射都跳过）。
  - **不进攻**：`resolve_melee_combats` 收集 clash 时，跳过溃退中的连。
  - **还手减半**：守方 `def_fire` 对溃退中的连再乘 `ROUT_RETURN_FIRE`。
  - **挨打也能撤**：`resolve_movement` 里，溃退中的连无视 `engaged`。减速规则照旧，控制区代价照旧。

- [ ] **Step 5：跑新测试，确认通过**

  命令：`cargo test --release --test org`

  预期：12 个测试全部通过。

- [ ] **Step 6：跑全量测试，确认通过，然后提交**

  旧测试如果失败，照 Task 1 Step 6 的规则处理。

  ```bash
  cargo test --release
  git add rust/src/engine.rs rust/tests/
  git commit -m "组织度归零由引擎接管溃退，无路可退就投降"
  ```

---

### Task 3: 协议、指挥官还原、录像

**Files:**
- Modify: `proto/p571.proto`
  - `UnitDelta` 加 `optional float org = 14; optional bool routing = 15;`
  - `WatchUnitDelta` 加 `optional float org = 16; optional bool routing = 17;`
  - 注释照文件里已有的风格写。
- Regenerate: `rust/src/pb.rs`，运行 `scripts/gen-proto.sh`。
- Modify: `rust/src/arena.rs`
  - `WatchUnit`、`UnitView` 各加 `#[serde(default = "full_org")] pub org: f64` 和 `#[serde(default)] pub routing: bool`；
  - 第 610 行和第 1107 行附近两处生成视图的地方，填 `u.morale` 和 `w.is_routing(&u.id)`；
  - `world_from_observation` 里 `morale: v.org`，并把 `routing` 为真的 id 放进还原出来的 `World.routing`；
  - `PROTOCOL_VERSION` 从 2 改成 3。
- Modify: `rust/src/wire.rs`
  - 编码端：首次下发和有变化时下发 `org`、`routing`，照 `strength`、`deployed` 的写法，`f32_ne` 比较；
  - 解码端：第 688 行和第 747 行的默认值写 `org: ORG_MAX, routing: false`，收到字段就更新。
- Modify: `rust/tests/wire.rs`，以及其他手写 `UnitView` / `WatchUnit` 字面量的地方（编译器会指出来）。

**Interfaces:**
- Consumes：Task 2 的 `World::is_routing`、`ORG_MAX`。
- Produces：`WatchUnit.org: f64`、`WatchUnit.routing: bool`，给 Task 4 用；`UnitView` 上同名字段。

- [ ] **Step 1：写失败的测试**
  - 扩展 `observation_deltas_roundtrip_even_when_ticks_are_skipped` 和 `watch_frame_deltas_roundtrip`：
    - 构造的视图里至少一个连 `org = 37.5`、`routing = true`；
    - 断言解码后相同。`same_obs` 也要比较这两个字段。
  - 新测试 `old_frame_without_org_defaults_full`：
    - 编码一个首次下发的 `WatchUnitDelta`，不带 `org` 和 `routing`；
    - 断言解码出来 `org == ORG_MAX`、`routing == false`。

- [ ] **Step 2：跑测试，确认失败**

  命令：`cargo test --release --test wire`

  预期：编译失败（字段不存在）。

- [ ] **Step 3：实现上面列的改动**

- [ ] **Step 4：跑测试，确认通过**

  命令：`cargo test --release --test wire`，然后 `cargo build --release --bins --features desktop`。

  预期：测试通过，编译成功，没有新的警告。

- [ ] **Step 5：端到端验证**

  录一局，确认外部指挥官那边能看到组织度和溃退状态：

  ```bash
  B=target/release/p571-bot
  target/release/p571-match --port 0 --tick-ms 15 --max-ticks 600 --seed 1,2 \
    --replay ~/Documents/p571复盘/组织度测试.p571 \
    --blue "$B --doctrine ai-gpt --name A" --red "$B --doctrine ai-hermes --name B"
  ```

  预期：比赛正常结束，复盘文件生成。

- [ ] **Step 6：全量测试，然后提交**

  ```bash
  cargo test --release
  git add proto/ rust/
  git commit -m "协议 3：单位带组织度和溃退状态，指挥官还原世界时一并还原"
  ```

---

### Task 4: 桌面观战显示组织度

**Files:**
- Modify: `rust/src/bin/p571-desktop/hud.rs`
  - `strength_bar` 旁边加 `org_bar(ui, ratio, width)`，绿色；
  - 第 340 行附近的详情面板加「组织 {:.0}/100」，溃退中的连加「溃退」标签。
- Modify: `rust/src/bin/p571-desktop/main.rs` 或 `view3d.rs` 里画单位牌子的地方：
  - 兵力条下面加一条细的绿色组织度条；
  - 溃退中的连加醒目标记（比如牌子闪烁或打一个白旗图标），具体样式由实现者决定。
- Modify: `rust/src/bin/p571-desktop/rules.rs`（如果它列了规则说明）：补一段组织度说明。

**Interfaces:**
- Consumes：Task 3 的 `WatchUnit.org`、`WatchUnit.routing`。

- [ ] **Step 1：实现**

- [ ] **Step 2：编译**

  命令：`cargo build --release --bins --features desktop`

  预期：成功，没有新警告。

- [ ] **Step 3：人工验证**

  命令：`target/release/p571-desktop --replay ~/Documents/p571复盘/组织度测试.p571`

  预期：
  - 牌子上能看到绿色组织度条；
  - 交战时组织度条往下掉；
  - 能看到溃退标记；
  - 点开一个连能看到组织度数值。

  截图或记录看到了什么，报告给用户。

- [ ] **Step 4：提交**

  ```bash
  git add rust/src/bin/p571-desktop/
  git commit -m "桌面观战：组织度条与溃退标记"
  ```

---

### Task 5: 规则文档

**Files:**
- Modify: `docs/rules.md`
  - 加「组织度」一节：伤害比例、恢复、低组织度、溃退、投降；
  - 在 `<!-- consts:begin -->` 常量对照表里加上 Global Constraints 列的 8 个常量。
- Modify: `rust/tests/rules_doc.rs`：`actual` 列表加这 8 个常量。
- Modify: `docs/combat-and-stacking.md`：伤害结算之后补一段「伤害同时打组织度」，并链接到 `rules.md` 的组织度一节。

- [ ] **Step 1：先改 `rules_doc.rs`，跑一遍确认失败**

  命令：`cargo test --release --test rules_doc`

  预期：失败，提示文档缺少这些常量。

- [ ] **Step 2：改文档**

- [ ] **Step 3：跑测试，确认通过，然后提交**

  ```bash
  cargo test --release --test rules_doc
  git add docs/ rust/tests/rules_doc.rs
  git commit -m "规则文档：组织度"
  ```

---

### Task 6: 实测与调参

**Files:**
- Modify: `rust/examples/lab_tournament.rs`：每局结束后累计并在汇总里打印：
  - 平均分胜负回合数、胜负方式分布；
  - 每局双方溃退次数、投降连数；
  - 溃退时平均兵力（`rout_strength_sum / routs`）。
- Modify: `docs/superpowers/specs/2026-12-29-organization-design.md`：末尾加「实测记录」一节。

- [ ] **Step 1：先跑一份基线**

  在加组织度之前的提交 `2049763` 上，用临时 worktree 跑一遍，记下它已有的输出（各对阵胜负，以及有的话平均回合数）。基线只用来对比，跑完就删掉 worktree。

  命令：`cargo run --release --example lab_tournament -- --games 2 --max-ticks 3000 --players ai-指挥链,ai-gpt,ai-hermes,ai-gemini,ai-claude,spearhead,ai-炮台`

- [ ] **Step 2：在当前分支跑同样的命令**

  同一时间只开一个后台任务。

- [ ] **Step 3：判断要不要调参，按数据定**
  - 平均回合数比基线长 50% 以上 → 死局倾向（打垮的连很快恢复又顶上来），把 `ORG_REGAIN` 调低；
  - 每局溃退少于 5 次 → 溃退几乎不发生，把 `ORG_DMG_RATIO` 调高；
  - 溃退时平均兵力低于 60 → 跟「打光」没区别，把 `ORG_DMG_RATIO` 调高；
  - 每次调一个参数，重跑 Step 2，最多三轮。三轮后还不满足就停下，把数据报告给用户。

- [ ] **Step 4：记录并提交**

  把每一轮的参数和数据写进设计文档的「实测记录」。参数如果改了，同步改 `rules.md` 常量表，然后跑 `cargo test --release`。

  ```bash
  git add rust/ docs/
  git commit -m "组织度实测与调参"
  ```

- [ ] **Step 5：向用户汇报**

  用表格对比基线和组织度版本，写清楚最终参数；附上 Task 3 录的复盘路径，再录一局最终参数下的对局给用户看。
