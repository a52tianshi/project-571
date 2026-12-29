# 补给、运输队、骑兵 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 加入骑兵和运输队两个兵种、补给条（只影响攻击）、由引擎自动调度的运输队。编制改为每方 80 步兵、20 炮兵、4 骑兵、20 运输队。

**Architecture:**
- `UnitKind` 增加 `Cavalry`、`Transport`。
- `UnitTemplate` 增加 `max_supply`，`Unit` 增加 `supply` 字段。运输队的 `supply` 表示车上装的货。
- 每回合两个新步骤：
  - 运输队调度：在溃退接管之后执行。
  - 扣补给：在组织度之后执行。
- 协议升到 4，新增补给字段。敌军的补给只在侦察距离（2 格）以内才下发。

**Tech Stack:** Rust（`rust/`），prost（`scripts/gen-proto.sh`），egui 桌面（feature `desktop`），Python 客户端 `bots/python/p571.py`。

**Spec:** `docs/superpowers/specs/2026-12-29-supply-cavalry-design.md`

## Global Constraints

- **旧 AI 只做编译所需的机械改动**（用户已同意），只改这 5 处，别处一行不动：
  - `src/ai/ai-gemini/mod.rs` 约 2674 行、2687 行：两处 `match u.kind`，把 `UnitKind::Infantry =>` 改为 `UnitKind::Infantry | UnitKind::Cavalry | UnitKind::Transport =>`；
  - `src/ai/ai-gemini/mod.rs` 约 2516 行：`sim_anchor_unit` 的 `Unit { .. }` 加一行 `supply: INFANTRY.max_supply,`；
  - `src/ai/ai-指挥链/mod.rs` 约 2759 行：同样改 Infantry 那一臂；
  - `src/ai/ai-炮台/mod.rs` 约 211 行：同上。
- **兵种模板**（`rust/src/engine.rs`）：

  | 兵种 | 兵力 | 组织度（`max_morale`） | 攻击 | 防御 | 射程 | 速度 | `max_supply` |
  |---|---:|---:|---:|---:|---:|---:|---:|
  | INFANTRY | 100 | 20 | 18 | 24 | 2 | 3 | 100 |
  | ARTILLERY | 20 | 10 | 10 | 10 | 10 | 2 | 500 |
  | CAVALRY | 100 | 20 | 18 | 24 | 2 | 6 | 150 |
  | TRANSPORT | 100 | 0 | 0 | 4 | 0 | 4 | 500（载重） |

- **运输队实际速度**：`move_speed(kind, tick)`，运输队奇数回合 4、偶数回合 5；其他兵种取模板里的 `speed`。
- **编制**：骑兵 `N / 25`，运输队 `N / 5`，步兵、炮兵不变。地图尺寸照旧，只按步兵和炮兵计算。
- **新常量**（全部 `pub`）：
  - `SUPPLY_FULL_ATTACK: f64 = 0.5`
  - `SUPPLY_MIN_ATTACK: f64 = 0.25`
  - `TRANSPORT_FLEE_RANGE: i32 = 4`
  - `TRANSPORT_MIN_NEED: f64 = 0.2`
  - `SUPPLY_SCOUT_RANGE: i32 = 2`
- **补给攻击系数**：`supply_factor(s) = if s >= 0.5 { 1.0 } else { 0.25 + 1.5 * s }`，其中 `s = supply / max_supply`。
- **每小时补给消耗**（静止 / 行军 / 普通战斗 / 激烈战斗）：
  - 步兵：1 / 2 / 5 / 15
  - 炮兵：1 / 3 / 100 / 200
  - 骑兵：2 / 4 / 8 / 20
  - 运输队：0
  - 每回合消耗 = 每小时消耗 × `SECONDS_PER_TICK` / 3600。
- **战斗状态**：
  - 本回合打了近战（进攻或防守）：激烈；
  - 本回合开过火（炮击或直射），或者掉了兵力：普通；
  - 有行军路线：行军；
  - 其余：静止。
- **协议**：
  - `PROTOCOL_VERSION = 4`；
  - pb `UnitKind` 增加 `CAVALRY = 2`、`TRANSPORT = 3`；
  - `UnitDelta.supply = 16`，`WatchUnitDelta.supply = 18`，`Template.max_supply = 6`，`Rules.cavalry = 15`，`Rules.transport = 16`。
- 提交信息用中文，结尾 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`。不 push。测试命令在 `rust/` 下执行：`cargo test --release`。

## Review Focus

1. **运输队和战斗连同格，敌人来打这一格**：主守军必须选战斗连，不能让防御只有 4 的运输队去挡。测试：Task 2 的 `transport_is_not_lead_defender`。
2. **运输队被近战贴上**：要能撤走，不能被 `engaged` 钉死。测试：Task 3 的 `transport_flees_when_attacked`。
3. **一方战斗单位全灭、只剩运输队**：判这一方被全歼；运输队站在敌方大本营上也不算攻占。测试：Task 1 的 `transports_do_not_count_for_victory`。
4. **补给降到 0**：攻击剩 25%，补给不再往下扣成负数。测试：Task 2 的 `supply_never_negative_and_attack_floor`。
5. **敌军在 2 格外、10 格内**：指挥官看得见这个单位，但看不到它的补给，还原出的世界里它按满补给处理。测试：Task 4 的 `enemy_supply_only_within_scout_range`。

---

### Task 1: 兵种、模板、编制、补给字段

**Files:**
- Modify: `rust/src/engine.rs`
  - `UnitKind`、`UnitTemplate`、`tpl`；
  - `Unit` 加 `#[serde(default)] pub supply: f64`；
  - `scenario_layout` 和 `new_scaled_seeded` 的出兵部分；
  - `spawn`：`supply = max_supply`；
  - `rebuild_occupancy` 里的堆叠计数；
  - `resolve_movement` 里的速度和控制区；
  - `check_victory`。
- Modify: 所有 `Unit { .. }` 字面量，加上 `supply`（编译器会指出来）。包括 `tests/*.rs`、`examples/bn_eval.rs`、`examples/duel.rs`、`src/arena.rs::world_from_observation`（这一处先写 `supply: tpl(v.kind).max_supply`，Task 4 再改），以及 Global Constraints 里列的 5 处旧 AI 改动。
- Modify: `rust/src/wire.rs`：`kind()` / `unit_kind()` 先把新兵种映射成 Infantry，Task 4 再补全；`rust/src/replay.rs:256`：骑兵算进步兵的计数，运输队不计。
- Create: `rust/tests/supply.rs`

**Interfaces:**
- Produces:
  - `UnitKind::{Cavalry, Transport}`（serde 名称为 `cavalry`、`transport`）；
  - `pub const CAVALRY: UnitTemplate`、`pub const TRANSPORT: UnitTemplate`；
  - `UnitTemplate.max_supply: f64`；
  - `Unit.supply: f64`；
  - `pub fn move_speed(kind: UnitKind, tick: i32) -> i32`；
  - `pub fn is_combat(kind: UnitKind) -> bool`（运输队以外都返回 true）。

- [ ] **Step 1：在 `tests/supply.rs` 写失败的测试**
  - `default_side_has_new_composition`：`World::new_scaled_seeded(GameMode::Ext, .., 100, 1, 2)`。断言：
    - 每方各兵种数量为 步兵 80、炮兵 20、骑兵 4、运输队 20；
    - 所有单位 `supply == tpl(kind).max_supply`；
    - 运输队的 `morale == 0`；
    - `(cols, rows) == (68, 56)`，地图大小不变。
  - `cavalry_moves_one_hex_per_tick`：空地上一个骑兵，`move_to` 指向 6 格外，`advance()` 3 回合后断言已经走了 3 格。
  - `transport_moves_three_hexes_in_two_ticks_on_average`：一个运输队走 9 格的路线，`advance()` 6 回合后断言走了 4 或 5 格，回合奇偶会影响结果，所以用 `(4..=5).contains`；再走到第 12 回合，断言走了 9 格。
  - `transports_do_not_count_for_victory`：
    - 红方只剩运输队，蓝方有一个步兵连。`advance()` 后断言 `winner == Some(Blue)`。
    - 另起一个世界：蓝方运输队站在红方大本营上，`advance()` 后断言 `hq_hold[0] == 0`。
  - `transport_does_not_dilute_stack_attack`：一格里放 1 个步兵加 1 个运输队，`rebuild_occupancy` 后断言步兵的 `attack_penalty == 1.0`。
  - `cavalry_projects_zoc`：已展开的骑兵（`still = DEPLOY_TICKS`）旁边，敌步兵从一个控制区格挪到另一个控制区格，进度要求是 12。

- [ ] **Step 2：跑测试，确认失败**

  `cargo test --release --test supply`

  预期：编译失败，`Cavalry`、`supply` 等都不存在。

- [ ] **Step 3：实现**
  - **出兵位置**：在炮兵列后面的后方列里放。骑兵放在 `rear_cols - 2` 列，运输队放在 `rear_cols - 1` 列，都从 `flank_rows` 行开始往下排，排满一列就换到再往后一列。红方镜像。
  - **id 格式**：`{p}-cav-NN`、`{p}-trn-NN`；名字为「蓝骑兵连 #NN」「蓝运输队 #NN」。
  - **堆叠**：`attack_penalty` 只按同格里非运输队的单位数计算。
  - **控制区**：用 `matches!(kind, Infantry | Cavalry)`。
  - **胜负**：`check_victory` 判全歼时只数 `is_combat` 的单位；判谁站在大本营上时，同样只看 `is_combat` 的单位。

- [ ] **Step 4：跑测试**

  `cargo test --release --test supply`，然后跑全量 `cargo test --release`。

  预期：全部通过。旧测试因为编制变了而失败的，比如数单位总数的测试，逐个看：如果只是写死了单位数，就改成新数；属于别的原因就停下来报告。

- [ ] **Step 5：提交**

  提交信息：「骑兵与运输队兵种、补给字段、每方 80/20/4/20 编制」

---

### Task 2: 补给消耗与攻击系数

**Files:**
- Modify: `rust/src/engine.rs`
  - `advance`；
  - `resolve_ranged_bombardments`：加参数 `fired: &mut [bool]`，开火的射手标 true；
  - `resolve_melee_combats`：加参数 `melee: &mut [bool]`，攻守双方都标 true；
  - 攻击力计算的三处：`shot_atk`、近战 `atk`、`def_fire`；
  - 选主守军的两处：直射和近战；
  - `apply_org` / `start_routs`：跳过运输队。
- Modify: `rust/tests/supply.rs`

**Interfaces:**
- Consumes：Task 1 的 `Unit.supply`、`max_supply`、`is_combat`。
- Produces：
  - `pub fn supply_factor(supply: f64, max_supply: f64) -> f64`（`max_supply == 0` 时返回 1）；
  - `pub fn supply_use_per_hour(kind: UnitKind, state: SupplyState) -> f64`；
  - `pub enum SupplyState { Rest, March, Fight, Heavy }`；
  - `fn apply_supply(&mut self, before: &[f64], fired: &[bool], melee: &[bool])`：私有，在 `advance` 里紧跟 `apply_org` 之后调用。

- [ ] **Step 1：写失败的测试**
  - `supply_factor_table`：分别断言 `supply_factor(100,100)==1`、`(50,100)==1`、`(40,100)==0.85`、`(20,100)==0.55`、`(0,100)==0.25`。浮点比较用 1e-9 容差。
  - `consumption_per_tick_by_state`：
    - 空地上一个静止的步兵，`advance()` 后补给为 `100 - 1/16`；
    - 一个行军中的步兵，`advance()` 后为 `100 - 2/16`；
    - 炮兵炮击 5 格外的敌人，`advance()` 后为 `500 - 100/16`；
    - 步兵发起近战，攻守双方都按「激烈」扣：攻方 `100 - 15/16`，守方 `100 - 15/16`；
    - 运输队 `advance()` 后补给（车上的货）不变。
  - `low_supply_cuts_attack`：复用 `tests/melee.rs` 首个测试的一对一场景。攻方补给设为 20（系数 0.55），断言守方掉的兵力是补给满时的 0.55 倍附近，用 `disable_variance` 后按比例比较，容差 1e-6。
  - `supply_never_negative_and_attack_floor`：步兵补给 0.01，激烈战斗一回合后断言 `supply == 0.0`；`supply_factor(0, 100) == 0.25`。
  - `transport_is_not_lead_defender`：一格里放步兵（兵力 50）加运输队（兵力 100），敌步兵进攻这一格。断言掉兵力的是步兵，运输队兵力仍为 100。
  - `transport_never_routs`：运输队被打掉兵力后，断言 `!is_routing`，`morale` 仍为 0。

- [ ] **Step 2：跑测试，确认失败**

  `cargo test --release --test supply`

  预期：新加的测试失败，或者因为 `supply_factor` 等不存在而编译失败。

- [ ] **Step 3：实现**
  - `supply_factor` 乘进三处攻击力：炮击和直射的 `shot_atk`、近战攻方的 `atk`、守方的 `def_fire`。
  - 选主守军：在所有守军里，先挑非运输队中兵力最高的；整格只有运输队时才选运输队。
  - `apply_supply`：按 Global Constraints 的战斗状态和消耗表扣补给，最低到 0。运输队不扣。

- [ ] **Step 4：跑测试**

  `cargo test --release --test supply`，然后跑全量。

  预期：全部通过。旧的伤害公式测试，开局补给满，系数为 1，结果应该不变。

- [ ] **Step 5：提交**

  提交信息：「补给：按交战状态消耗，补给低于一半攻击打折」

---

### Task 3: 运输队自动调度

**Files:**
- Modify: `rust/src/engine.rs`
  - `World` 加 `pub transport_target: HashMap<String, String>`，表示运输队 id 到目标 id，在两处构造里初始化；
  - 新函数 `dispatch_transports`；
  - `advance` 里在 `update_routing` 之后调用它；
  - `apply_orders`：给运输队的命令一律拒收，说明为 `"{id}：运输队由引擎调度"`；
  - `resolve_movement`：运输队像溃退的连一样，不受 `engaged` 限制；
  - 近战守方「行军中挨打清零进度」这一条，运输队豁免。
- Modify: `rust/src/arena.rs`：`SideStats.routing_rejected` 改名为 `engine_rejected`，「溃退中」和「运输队由引擎调度」两种拒收都计入；同步改 `tests/arena.rs` 里的引用。
- Modify: `rust/tests/supply.rs`

**Interfaces:**
- Consumes：Task 1、Task 2。
- Produces：`fn dispatch_transports(&mut self)`（私有）、`World.transport_target`；统计用 `pub transports_lost: [i32; 2]`（在 `prune_destroyed_units` 里累加）。

- [ ] **Step 1：写失败的测试**
  - `transport_refills_at_hq`：空车（`supply = 0`）的运输队放在己方大本营那一格，`advance()` 后 `supply == 500`。
  - `transport_delivers_to_needy_unit`：
    - 一个步兵连补给 10，离大本营 6 格；一个满载运输队在大本营。
    - 最多 `advance()` 30 回合，断言期间步兵补给回到 ≥ 99（中间的消耗可以忽略），运输队载货相应减少。
  - `one_transport_per_target`：两个运输队、一个缺补给的连，`advance()` 一次后，断言 `transport_target` 里只有一个运输队指向这个连。
  - `transport_flees_when_attacked`：
    - 运输队在 (40,30)，敌步兵在 (41,30) 每回合进攻它，`advance()` 4 回合。
    - 断言运输队已经离开 (40,30) 或者被歼灭；如果还活着，它离敌人的距离要比开始时远。
  - `transport_rejects_orders`：给运输队下 `hold`，断言拒收说明里含「运输队由引擎调度」。
  - `skips_units_not_in_need`：步兵补给 85（缺口 15% < 20%），附近有满载运输队。`advance()` 后断言 `transport_target` 里没有指向这个连的项。

- [ ] **Step 2：跑测试，确认失败**

  `cargo test --release --test supply`

- [ ] **Step 3：实现 `dispatch_transports`**

  每回合对每个活着的运输队按顺序处理（按 `units` 的下标顺序，保证结果确定）：

  ```text
  1. 在己方大本营那一格：supply = TRANSPORT.max_supply。
  2. TRANSPORT_FLEE_RANGE 格内有敌方战斗单位：清掉目标，路线设为去大本营，处理下一个运输队。
  3. 当前目标已经阵亡，或者不再需要补给（缺口 < 上限 × TRANSPORT_MIN_NEED）：清掉目标。
  4. 有目标，并且和目标同格或相邻：
     交付 d = min(supply, max_supply − 目标补给)；目标补给 += d，运输队 supply −= d。
     清掉目标，回到第 3 步之后接着选下一个目标。
  5. 没有目标，并且 supply > 0：
     从己方 is_combat 单位里，选还没被别的运输队认领、缺口比例 ≥ TRANSPORT_MIN_NEED 的，
     按 (缺口比例降序, 到运输队的距离升序, 单位下标) 取第一个作为目标。
  6. 有目标：路线不是通向目标当前位置时，用 find_route 重算一次。
     没有目标，或者 supply == 0：路线设为去大本营。
     只在终点变化时才重算，避免每回合把行军进度清零。
  ```

- [ ] **Step 4：跑测试**

  `cargo test --release --test supply`，然后跑全量，包括 `tests/arena.rs` 的拒收比例测试。

- [ ] **Step 5：提交**

  提交信息：「运输队由引擎自动调度：大本营装货、送给缺补给的连、见敌就撤」

---

### Task 4: 协议 4、侦察距离、指挥官还原、Python 客户端

**Files:**
- Modify: `proto/p571.proto`，按 Global Constraints 里的字段号添加；然后运行 `scripts/gen-proto.sh`。
- Modify: `rust/src/arena.rs`
  - `UnitView` 加 `#[serde(default)] pub supply: Option<f64>`：己方单位和侦察距离内的敌军为 `Some`，其余为 `None`；
  - `WatchUnit` 加 `#[serde(default)] pub supply: f64`；
  - `to_observation` 里，敌军单位只有离 `you` 一方任一单位 ≤ `SUPPLY_SCOUT_RANGE` 格时才保留 `supply`；
  - `world_from_observation`：`supply: v.supply.unwrap_or(tpl(v.kind).max_supply)`；
  - `TemplateView` 加 `max_supply`，`Rules` 加 `cavalry` 和 `transport`；
  - `PROTOCOL_VERSION = 4`。
- Modify: `rust/src/wire.rs`
  - 兵种映射补全；
  - 补给的编码规则：首次下发时，值等于 `max_supply` 就不带这个字段，未知（`None`）发 `-1.0`；之后有变化才发，变成未知也发 `-1.0`；
  - 解码：`-1` 解成 `None`，首次下发没带这个字段就解成 `Some(max_supply)`，做法和组织度一样，等兵种确定后再填。
- Modify: 桌面端里手写 `WatchUnit` / `UnitView` 的地方（编译器会指出来）。
- Modify: `bots/python/p571.py`：兵种映射加 `cavalry` 和 `transport`，读 `supply`（`-1` 表示未知，记成 `None`），常量表加上各兵种的补给上限。
- Modify: `docs/protocol.md`：版本号改成 4，说明 `supply` 字段和侦察距离。
- Modify: `rust/tests/wire.rs`

**Interfaces:**
- Consumes：Task 1 到 3。
- Produces：`WatchUnit.supply: f64`，给 Task 5 用。

- [ ] **Step 1：写失败的测试**
  - 扩展两个往返测试：`same_obs` 和观战帧都要比较 `supply`，`f32` 舍入后相等。在第 50 回合把一个蓝连的补给设为 33.3，保证测到不满的补给。
  - `enemy_supply_only_within_scout_range`：
    - 蓝步兵在 (40,30)。红步兵 A 在 (42,30)，距离 2；红步兵 B 在 (46,30)，距离 6。两个红连的补给都设为 10。
    - `observe(&w, Blue, ..)` 之后断言：A 的 `supply == Some(10)`，B 的 `supply == None`；`world_from_observation` 还原后，B 的补给为 100。
  - `new_kinds_roundtrip`：骑兵和运输队编码再解码后，兵种不变。
  - Python 部分（手工跑，结果写进 ledger）：构造一个带 `supply = -1` 的 `UnitDelta` 给 `State.apply`，断言解出来是 `None`。

- [ ] **Step 2：跑测试，确认失败**

  `cargo test --release --test wire`

- [ ] **Step 3：实现上面列的改动**

- [ ] **Step 4：跑测试、编译、端到端**

  `cargo test --release --test wire`；`cargo build --release --bins --features desktop`；然后用 `p571-match` 录一局，复盘文件存为 `~/Documents/p571复盘/补给测试.p571`（gpt 对 hermes，600 回合）。

  预期：测试通过，编译无新警告，对局正常结束。

- [ ] **Step 5：全量测试，然后提交**

  提交信息：「协议 4：骑兵、运输队、补给（敌军补给只在侦察距离 2 格内可见）」

---

### Task 5: 桌面观战

**Files:**
- Modify: `rust/src/bin/p571-desktop/main.rs`
  - 2D 兵牌符号：骑兵是一道从左下到右上的斜线，北约骑兵符号；运输队是一个实心小方块加两个小圆，代表车和轮子；
  - 在组织度条下面再画一条黄色的补给条，按 `supply / max_supply`；运输队没有组织度，所以只画补给条（车上的货）；
  - 详情行加上「补给 x/y」。
- Modify: `rust/src/bin/p571-desktop/view3d.rs`：3D 小牌和大牌上，骑兵画斜线，运输队画圆点加横线。
- Modify: `rust/src/bin/p571-desktop/hud.rs`：列表里加一项「补给 x」。

- [ ] **Step 1：实现**

- [ ] **Step 2：编译**

  `cargo build --release --bins --features desktop`

  预期：编译成功。

- [ ] **Step 3：截图验证**

  `--replay ~/Documents/p571复盘/补给测试.p571 --replay-tick 150 --2d --cam-zoom 2.5 --screenshot <scratchpad>/supply2d.png --after 6`

  看截图，确认三件事：骑兵和运输队的符号能分清；能看到黄色补给条；运输队在后方和前线之间往返。

- [ ] **Step 4：提交**

  提交信息：「桌面观战：骑兵与运输队符号、补给条」

---

### Task 6: 规则文档

**Files:**
- Modify: `docs/rules.md`
  - 兵种表加骑兵、运输队两列，并加补给上限一行；
  - 结算顺序加「运输队调度」「扣补给」两步；
  - 新加一节「4.6 补给与运输队」；
  - 开局一节写上新编制；
  - 常量表加上：`CAVALRY.speed`、`CAVALRY.max_supply`、`TRANSPORT.speed`、`TRANSPORT.defense`、`TRANSPORT.max_supply`、`INFANTRY.max_supply`、`ARTILLERY.max_supply`，以及 5 个新常量。
- Modify: `rust/tests/rules_doc.rs`：在 `actual` 列表里加上这 12 项。
- Modify: `docs/units-and-templates.md`：兵种表加两行。

- [ ] **Step 1：先改 `rules_doc.rs`，确认测试失败**

  `cargo test --release --test rules_doc`

  预期：失败，提示常量对照表缺项。

- [ ] **Step 2：改文档，跑测试确认通过，然后提交**

  提交信息：「规则文档：补给、运输队、骑兵」

---

### Task 7: 实测

**Files:**
- Modify: `rust/examples/lab_tournament.rs`：每回合采样，汇总后打印：
  - 步兵、炮兵各自的平均补给比例；
  - 补给低于 50% 的「连·回合」占比；
  - 运输队利用率，即有目标或车上有货、正在途中的「队·回合」占比；
  - 每局被歼灭的运输队数。
- Modify: `docs/superpowers/specs/2026-12-29-supply-cavalry-design.md`：末尾加「实测记录」。

- [ ] **Step 1：跑基线**

  在 `main`（`fd45c31`，组织度版）的临时 worktree 里跑：`lab_tournament --games 2 --max-ticks 3000 --players ai-指挥链,ai-gpt,ai-hermes,ai-gemini,ai-claude,spearhead,ai-炮台`。

  基线和本分支两次运行放在同一个后台任务里，先后执行，同时只开这一个后台任务。

- [ ] **Step 2：记录，不调参**

  数值都是用户定的，不擅自改。补给几乎从不低于 50%，或者大面积打空，都只报告给用户。把数据写进「实测记录」，然后提交。

- [ ] **Step 3：向用户汇报**

  内容包括：对比表、复盘路径，以及数据是否显示补给线起了作用（比如低补给占比、运输队损失）。
