# 对战协议：游戏本体 + 两个独立指挥官进程

游戏本体（`p571-match`，或公网上的对战服务器 `p571-server`）只负责规则与推进回合；开战后，蓝红双方各由一个**独立进程**指挥。指挥官可以用任何语言写，只要会开 TCP 连接、收发 **protobuf** 消息。这样就能：

- **人机**：你写的程序 vs 自带 AI（`p571-bot --doctrine encircle`）；
- **PvP**：两个人各写一个程序互打；
- **机机**：自带 AI 互打。

游戏本体对两边一视同仁，不知道也不关心对面是谁。

- **协议定义**：[`proto/p571.proto`](../proto/p571.proto)，是唯一的权威定义，本文只做说明。
- **对应源码**：`rust/src/wire.rs`（编码、分帧、增量）、`rust/src/arena.rs`（对战循环）、`rust/src/bin/p571-match.rs`、`rust/src/bin/p571-bot.rs`。
- **Python 示例**：`bots/python/p571.py` 是收发与增量合并的小工具，`bots/python/charge_bot.py` 是一个示例 AI。

> **当前协议版本 6**：版本 6 加了挖掘朝向命令 `Order.dig` 和运输队送货命令 `Order.deliver`；版本 5 加了昼夜（`Observe.vision_range` 和夜晚的规则参数）；版本 3 加了组织度 `org` 和溃退 `routing`，版本 4 加了骑兵、运输队两个兵种和补给 `supply`。
>
> 版本 2（2026-12-22 起）由每行一条 JSON 改为 protobuf，并且局面只发变化。当时按 100 对 100、每回合 200 ms 实测，每个指挥官每秒从约 210 KB 降到约 11 KB，每个观众从约 190 KB 降到约 14 KB（`cargo run --release --example wire_size`）。

---

## 1. 快速开始

```bash
cd rust && cargo build --release
pip install protobuf          # Python 示例需要

# 自带 AI 互打（游戏本体会自动启动两个指挥官进程）
./target/release/p571-match --port 0 \
  --blue "./target/release/p571-bot --doctrine encircle" \
  --red  "./target/release/p571-bot --doctrine counter"

# 你的 Python 程序 vs 自带 AI
./target/release/p571-match --port 0 \
  --blue "python3 ../bots/python/charge_bot.py" \
  --red  "./target/release/p571-bot --doctrine counter"

# 连 571 对战服务器，跟服务器的合围歼灭 AI 打
P571_ADDR=157.10.162.210:5710 python3 ../bots/python/charge_bot.py --vs encircle
```

`p571-match` 参数：
- `--port`：`0` 表示随机端口；
- `--size`：每方连数（默认 100）；
- `--max-ticks`：默认 2688（7 天）；
- `--tick-ms`：每回合间隔（默认 100）；
- `--seed A,B`：固定开局随机种子；
- `--blue` / `--red`：自动启动的指挥官命令；
- `--replay 文件.p571`：录复盘并生成战报，见 [复盘与战报](./replay.md)。

用 `--blue` / `--red` 启动的进程会拿到环境变量：
- `P571_ADDR`：要连的地址，如 `127.0.0.1:58425`；
- `P571_SIDE`：`blue` / `red`；
- `P571_ROOM`：仅对战服务器，要进的房间。

自带 AI（`p571-bot --doctrine`）：写 AI 的 ID：`encircle`、`recon`、`spearhead`、`dispersed`、`attrition`、`counter`，以及擂台选手 `ai-claude`、`ai-gpt`、`ai-gemini`、`ai-hermes`、`ai-指挥链`、`ai-炮台`。

---

## 2. 传输与一局的流程

**分帧**：TCP 上每条消息 = varint 编码的长度（字节数）+ protobuf 消息本体，与官方的 `writeDelimitedTo` / `parseDelimitedFrom` 相同，不压缩。客户端只发 `ClientMsg`，服务器只发 `ServerMsg`，两者都是 `oneof`。

```
指挥官 → 本体   ClientMsg.hello                 连上后第一条
本体 → 指挥官   ServerMsg.welcome               两人都连上后各发一条（含规则参数）
本体每隔 tick_ms 推进一回合：
  执行双方已经送到的全部 orders（按到达顺序，后到的覆盖先到的）
  推进一回合
  本体 → 双方   ServerMsg.observe（增量）       立即发出新局面
指挥官随时   ClientMsg.orders（tick = 依据的局面回合号）
本体 → 双方     ServerMsg.end                   分出胜负或达到回合上限
```

**一律实时结算，不等任何一方**：
- 命令晚了就晚几回合生效，**AI 慢是 AI 自己的问题**。`orders.tick` 写你依据的那份局面的回合号，本体据此统计你慢了几回合。
- 对方还没读完上一份局面时，本体只发最新的那份；增量是相对"上次实际发给你的"计算的，跳过的回合不影响正确性。被拒说明会合并到下一份局面里，不会丢。
- `path` 命令迟到时，若部队已沿这条路线走了几步，会自动跳过已走过的那一段。
- 命令是持续的：部队会一直沿已下达的路线走、一直炮击已指定的目标，直到你改变它。每回合只给需要调整的部队下令即可，也可以不回。
- 建议：每次读到局面时，先把缓冲里积压的消息都读掉（每一条都要合并），只按最新的局面出招。自带的 `p571-bot` 就是这样做的。
- 编码、解码和网络收发都在每个连接自己的线程里，本体每回合只做结算。实测 2500 对 2500 时每回合中位数约 1.5 ms、最慢约 9.4 ms，不受指挥官快慢影响。
- 结束时 `p571-match` 会打印每一方的统计：命令数、被拒数、没送到命令的回合数、命令平均 / 最多晚几回合生效、因读得慢被替换掉的局面数。

---

## 3. 消息

字段的完整定义见 `proto/p571.proto`。下面是要点。

### Hello（指挥官 → 本体）

`name` 名字；`side` 要求的阵营（`SIDE_NONE` = 不挑）。两人都要求同一方时先到先得，另一人补位。

连**对战服务器**（`p571-server`，见 [server.md](./server.md)）时还可以带三个可选字段。连本机的 `p571-match` 时它们会被忽略：

| 字段 | 含义 |
|---|---|
| `room` | 进指定房间。房间不存在就新开一个，等别人用同一个房间名进来。 |
| `vs` | 新开房间，请服务器派自带 AI 当对手：AI 的 ID，如 `encircle`。 |
| `size` | 新开房间时的每方连数，服务器会限制在 50～250。 |

三个都不带时自动配对：进一个正在等人的公开房间，没有就新开一个等人。房间满了、或服务器房间数到了上限时，服务器直接回一条 `End`，`reason` 写明原因，然后断开。

### Welcome（本体 → 指挥官）

内容：`protocol`（当前为 6）、`side`、`opponent`、`cols`、`rows`、`units_per_side`（档位 = 步兵 + 炮兵连数，骑兵和运输队另算），以及规则参数 `rules`：
- `hex_move_cost`：走一格的行军点数（一回合最多走 2 格）；
- `infantry` / `artillery` / `cavalry` / `transport`：兵种模板，包括兵力上限、攻、防、射程、速度、补给上限 `max_supply`（运输队是满兵力时的载重，实际按兵力比例减少）；
- `max_ticks`、`tick_ms`；
- `vision_range`：白天的视野半径（格）；`night_vision_range`：夜里的；`night_start_hour` / `night_end_hour`：夜晚的起止钟点（开战是第 1 天 06:00，每回合 225 秒）；
- `spotted_fire_factor`：炮兵自己看不见目标、靠友军看着时的炮击伤害倍数；
- `hq_blue` / `hq_red`：双方大本营位置（公开）；
- `entrench_max` / `entrench_reduction` / `entrench_reduction_fire` / `entrench_reduction_art`：战壕规则。工事是数值 0～`entrench_max`（240），有部队停着、本回合没交战就每回合 +1；满值时近战 / 步兵直射 / 炮击分别减免这么多伤害，不满按比例。`entrench_levels` 已不用（空）。见 combat-and-stacking.md 第 8 节。单位的 `entrench` 是所在格工事最深一面的数值。

`Welcome` 还带地图（平地图这三项都是空的）：
- `heights`：每格海拔，一格 1 字节，单位 10 米，按 `row * cols + col` 排；
- `ground`：每格地面，一格 1 字节：0 陆地、1 水（走不进去）、2 目标城区、3 其他城区、4 水田、5 灌丛疏林、6 密林；战役里的驻防部队走出防区的命令会被截断（理由「不能离开防区」）；
- `campaign`：战役 ID：`wenzhou1941`、`wenzhou1942`、`wenzhou1944`。战役的开局回合不是 0，胜负条件也不同，见 [规则总览第 12 节](./rules.md#12-地形与战役)。

### Observe（本体 → 指挥官，每回合一条，增量）

**完整局面**：己方全部存活部队，加上视野内的敌军（**战争迷雾**：己方任一单位白天 10 格、夜里 4 格内，当前值在 `vision_range`）。敌军不带路线、炮击目标、行军进度，意图不可见。

**只发变化**：
- 每个单位在本连接里有一个 `handle`（编号）。
- 第一次出现，或离开视野后再出现时，`UnitDelta` 带上 `id`（如 `b-inf-001`）和全部字段；之后只带变了的字段，没带的沿用上一次的值。
- `org`：组织度（步兵上限 20、炮兵 10）。**满组织度时不发这个字段**，所以第一次出现时没带 `org` = 满值（按兵种）。`routing`：组织度归零、溃退中，由引擎接管撤退，给它下的命令会被拒收（理由「溃退中，不听指挥」）。规则见 [规则总览 4.5 节](./rules.md#45-组织度参考钢铁雄心)。
- `kind`：`INFANTRY` / `ARTILLERY` / `CAVALRY`（骑兵，属性同步兵、每回合 1 格）/ `TRANSPORT`（运输队，平时引擎自动送货，也可以用 `deliver` / `path` / `move_to` / `hold` 指挥）。
- `supply`：补给（运输队是车上的货）。**满补给时不发**，第一次出现没带 = 满（按兵种）。敌军只有离我方任一单位 **2 格以内**（侦察距离）才带真实补给，更远的发 `-1` = 看不到。规则见 [规则总览 4.6 节](./rules.md#46-补给与运输队)。
- 路线有两种更新方式：`path` 给出新路线；`path_pop = k` 表示沿原路线走掉了开头 k 格。
- `clear_bombard` 表示炮击目标被清除。
- `removed` 列出离开视野或被消灭的单位。
- 接收方维护一张 `handle → 单位` 表，每条都合并进去，就得到完整局面。Python 见 `p571.py` 的 `State.apply`，Rust 见 `wire::ServerDecoder`。

**其他字段**：
- `events`：本回合视野内的交战，`ranged` 是炮击或步兵火力，`melee` 是近战；`destroyed` 为该事件歼灭的连数。`from`（射击来源）只保留视野内的位置：被视野外的炮击中时，你知道挨打了，但看不到炮位。这一项不是增量。
- `rejected`：上一回合你的命令里被拒绝或被截断的说明。
- `trench`：工事有变化的格子（工事是地图属性、有朝向，跟谁占着无关）。只发视野内的，视野外保持你上次看到的样子；第一份里发所有看得见的有工事的格子。
  每个数（uint64）= `(格子序号 << 48) | 6 个方向的工事数值`，格子序号 = `row * cols + col`（偏移坐标），每个方向 1 字节（0～240），方向 0 在最低字节；
  方向顺序同邻格：`(+1,0) (+1,-1) (0,-1) (-1,0) (-1,+1) (0,+1)`。朝某个方向的工事护住从该方向和左右相邻两个方向来的近战与步兵直射，炮击按最深的一面算。
  Python 小工具把它合并进 `conn.state.trench`（`{格子序号: [6 个方向的工事数值]}`）。

### Orders（指挥官 → 本体）

`tick` 写你依据的局面回合号。`think_us`（可选）自报这批命令算了多少微秒（从收到局面到出招），观战画面会显示双方 AI 的计算时间（当前 / 平均 / 最慢）和命令晚到几回合；不填显示“未报告”。自带 AI（`p571-bot`）都会报。每条 `Order` 用 `unit`（部队 ID 字符串）指定部队，只取一种命令（优先级 `hold` > `bombard` > `path` > `move_to`）：

| 命令 | 含义 | 何时被拒 |
|---|---|---|
| `move_to` | 前往某格，由引擎寻路。目标有敌军时：炮兵若在射程内直接炮击，步兵走到相邻格后发起近战 | 目标越界 |
| `path` | 按指定路线走（`HexList`，依次 q0 r0 q1 r1 …）；每步必须与上一步相邻。最后一步可以是敌占格，走到相邻格后发起近战 | 第一个不相邻 / 越界的步及之后被截断 |
| `bombard` | 炮击某格 | 不是炮兵；距离不在 `2..=射程` 内；目标格没有敌军；全军都看不见目标格 |
| `hold` | 原地固守：清空路线与炮击目标 | — |
| `dig` | 战壕朝哪面挖：0～5 是六个方向（序号同 `trench`），-1 交回引擎自动。可以单独下，也能和上面任一种一起下；一直有效，直到改令或离开这一格 | 不在 -1～5 内 |
| `deliver` | 只给运输队：送货给这个己方连（部队 ID），送到自动交回引擎；和 `path` 一起下 = 先走这条路；空字符串 = 交回引擎自动 | 不是运输队；对方不是己方存活的战斗部队，或不在同一条补给线 |

只能指挥己方存活的部队；溃退中的连由引擎接管，给它们下的命令也会被拒。运输队听令后走完路线就停着等下一条，直到 `deliver` 空字符串交回自动；2 格内出现敌军会自动逃跑，停车命令随之作废。被拒不影响同一批里的其他命令。

### End（本体 → 指挥官）

`tick`、`winner`（`SIDE_NONE` 表示打满回合上限未分胜负）、`reason`。

---

## 4. 坐标与距离

- 地图是尖顶六角格，`cols × rows` 个格子。协议里的坐标一律是**轴向坐标** `{"q","r"}`。
- 与屏幕行列 `(col, row)` 的换算（奇数行右移半格）：`q = col − (row − (row & 1)) / 2`，`r = row`；反过来 `col = q + (r − (r & 1)) / 2`。合法范围 `0 ≤ col < cols`、`0 ≤ row < rows`。
- 6 个相邻格：`(q+1,r) (q+1,r−1) (q,r−1) (q−1,r) (q−1,r+1) (q,r+1)`。
- 距离：`(|Δq| + |Δr| + |Δq+Δr|) / 2`。

规则细节（移动、堆叠、炮击、近战、胜负）见 [`map-and-movement.md`](./map-and-movement.md)、[`combat-and-stacking.md`](./combat-and-stacking.md)。

---

## 5. 写自己的指挥官

1. **生成代码**：用 `protoc` 由 `proto/p571.proto` 生成你所用语言的代码。Python 的已经生成好：`bots/python/p571_pb2.py`。
2. **收发**：按"varint 长度 + 消息"读写。
3. **维护局面**：把每条 `Observe` 的增量合并进自己的单位表。

最小骨架（Python，用仓库里的 `p571.py`；完整示例见 `bots/python/charge_bot.py`）：

```python
from p571 import Connection
conn = Connection()                     # 读 P571_ADDR
conn.hello("我的AI")                    # 读 P571_SIDE / P571_ROOM
for msg in conn.messages():
    kind = msg.WhichOneof("msg")
    if kind == "observe":
        st = conn.state                 # 已合并好的完整局面
        orders = [conn.move(u.id, target) for u in st.mine()]   # 你的策略
        conn.orders(msg.observe.tick, orders)
    elif kind == "end":
        break
```

建议：
- 不必每回合都回 `orders`；没回的回合会计入“没送到命令”的统计。
- 不必每回合给所有部队下令；命令是持续的。
- 盯着 `rejected` 调试。
- 想复现某一局，用 `--seed A,B` 固定随机种子。

自带 AI 指挥官（`p571-bot`）本身也是按这个协议写的，可以当作参考实现：每回合在自己进程里还原局面、运行内置 AI，把结果翻译成 `path` / `bombard` / `hold` 命令发回。

## 6. 观众与主机模式（桌面观战程序就是一个观众）

`p571-match --host` 以主机模式运行：本体自己启动双方指挥官，常驻运行，并在 `--port` 上接受**观众**。对战服务器上的房间也接受观众，见 [server.md](./server.md)。

```bash
./target/release/p571-match --host --port 5800 --size 100 --blue-ai encircle --red-ai counter --tick-ms 100 --play
# 换成自己的程序：--blue "python3 ../bots/python/charge_bot.py"
```

启动后标准输出第一行是 `P571_HOST <地址>`。观众的消息：

| 方向 | 消息 | 说明 |
|---|---|---|
| 观众 → 本体 | `ClientMsg.watch` | 连上后第一条（代替 hello）。连对战服务器时带 `room`，房主再带 `key`。对战服务器上比赛中只能以 `side` 一方的视角观战：服务器按这一方的视野过滤，防止开全图作弊。本机主机模式不过滤 |
| 观众 → 本体 | `ClientMsg.control`：`pause` / `resume` | 暂停 / 继续 |
| 观众 → 本体 | `ClientMsg.control`：`speed_tick_ms` | 每回合间隔（毫秒） |
| 观众 → 本体 | `ClientMsg.control`：`step` | 暂停并推进 n 回合（仅本机主机模式） |
| 观众 → 本体 | `ClientMsg.control`：`reset` | 重开，字段都可省略，省略则沿用（仅本机主机模式） |
| 观众 → 本体 | `ClientMsg.control`：`doctrine` | 对局中把一方换成某个自带 AI（仅本机主机模式） |
| 本体 → 观众 | `ServerMsg.frame`（增量） | 完整局面，见下 |

`Frame` 的内容：
- 双方全部部队，含下一步与炮击目标；单位增量方式同 `Observe`；
- 交战、战报（只发新增的 `new_logs`）；
- 工事：`trench`，格式同 `Observe.trench`，只发有变化的格子；
- 地图归属：第一帧发位图 `tile_ctrl`，之后只发翻转的格子 `tile_flips`；
- 指挥官名字与 AI、`paused`、`tick_ms`、`engine_ms` 等，其中很少变的文字字段只在变化时发。

- 局面有变化（推进、控制命令）才发；观众读得慢时只发最新一份（增量相对上次实际发出的内容）。
- 加 `--exit-when-alone` 时，观众全部离开后本体退出。桌面程序启动的本体就是这样，关掉窗口不会留下进程。
- 多个观众可同时连入。本机主机模式下控制命令对所有观众生效；对战服务器上只有房主能调速 / 暂停。
