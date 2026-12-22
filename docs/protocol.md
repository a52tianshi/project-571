# 对战协议：游戏本体 + 两个独立指挥官进程

游戏本体（`p571-match`）只负责规则与推进回合；开战后，蓝红双方各由一个**独立进程**指挥。指挥官可以用任何语言写，只要会开 TCP 连接、按行收发 JSON。这样就能：

- **人机**：你写的程序 vs 自带 AI（`p571-bot --doctrine ...`）；
- **PvP**：两个人各写一个程序互打；
- **机机**：自带 AI 的不同流派互打。

游戏本体对两边一视同仁，不知道也不关心对面是谁。

对应源码：`rust/src/arena.rs`（协议与对战循环）、`rust/src/bin/p571-match.rs`、`rust/src/bin/p571-bot.rs`、示例 `bots/python/charge_bot.py`。

---

## 1. 快速开始

```bash
cd rust && cargo build --release

# 自带 AI 互打（游戏本体会自动启动两个指挥官进程）
./target/release/p571-match --port 0 \
  --blue "./target/release/p571-bot --doctrine counter" \
  --red  "./target/release/p571-bot --doctrine spearhead"

# 你的 Python 程序 vs 自带 AI
./target/release/p571-match --port 0 \
  --blue "python3 ../bots/python/charge_bot.py" \
  --red  "./target/release/p571-bot --doctrine counter"

# 只开游戏本体，两个指挥官自己在别的终端（或别的机器，需改监听地址）启动
./target/release/p571-match --port 5800
P571_ADDR=127.0.0.1:5800 P571_SIDE=blue python3 ../bots/python/charge_bot.py
./target/release/p571-bot --addr 127.0.0.1:5800 --side red --doctrine spearhead
```

`p571-match` 参数：`--port`（`0` 表示随机端口）、`--size` 每方连数（默认 100）、`--max-ticks`（默认 2000）、`--tick-ms` 每回合间隔（默认 100）、`--seed A,B` 固定开局随机种子、`--blue` / `--red` 自动启动的指挥官命令。

用 `--blue` / `--red` 启动的进程会拿到两个环境变量：`P571_ADDR`（要连的地址，如 `127.0.0.1:58425`）和 `P571_SIDE`（`blue` / `red`）。

自带流派（`p571-bot --doctrine`）：`balanced` 均衡、`spearhead` 弱点突破、`dispersed` 分散、`attrition` 消耗、`counter` 机动防御。

---

## 2. 一局的流程

```
指挥官 → 本体   {"type":"hello", ...}            连上后第一条
本体 → 指挥官   {"type":"welcome", ...}          两人都连上后各发一条
本体每隔 tick_ms 推进一回合：
  执行双方已经送到的全部 orders（按到达顺序，后到的覆盖先到的）
  推进一回合
  本体 → 双方   {"type":"observe", "tick":N, ...}   立即发出新局面
指挥官随时   {"type":"orders", "tick":N, ...}      看完局面 N 后回复，下一回合推进前送到就在下一回合生效
本体 → 双方     {"type":"end", ...}              分出胜负或达到回合上限
```

**一律实时结算，不等任何一方**：
- 命令晚了就晚几回合生效，**AI 慢是 AI 自己的问题**。`orders.tick` 写你依据的那份局面的回合号，本体据此统计你慢了几回合。
- 对方还没读完上一份局面时，本体会把待发的那份换成最新的（旧的不再发），保证你拿到的总是最新局面；被拒说明会合并到下一份局面里，不会丢。
- `path` 命令迟到时，若部队已沿这条路线走了几步，会自动跳过已走过的那一段。
- 命令是持续的：部队会一直沿已下达的路线走、一直炮击已指定的目标，直到你改变它。每回合只给需要调整的部队下令即可，也可以不回。
- 建议：每次读到局面时，先把缓冲里积压的局面都读掉、只处理最新一份（自带的 `p571-bot` 就是这样做的）。
- 游戏本体的 JSON 解析、序列化和网络收发都在每个连接自己的线程里，本体每回合只做结算；实测 2500 对 2500 时每回合中位数约 1.5 ms、最慢约 9.4 ms，不受指挥官快慢影响。
- 结束时 `p571-match` 会打印每一方的命令数、被拒数、没送到命令的回合数、命令平均 / 最多晚几回合生效，以及因读得慢被替换掉的局面数。

- 每条消息是**一行** JSON（UTF-8），以 `\n` 结尾。

---

## 3. 消息格式

### hello（指挥官 → 本体）

```json
{"type":"hello","name":"我的AI","side":"blue"}
```

`side` 可省略或为 `null`，表示不挑阵营。两人都要求同一方时先到先得，另一人补位。

连**对战服务器**（`p571-server`，见 [server.md](./server.md)）时，hello 还可以带三个可选字段，连本机的 `p571-match` 时会被忽略：

| 字段 | 含义 |
|---|---|
| `room` | 进指定房间。房间不存在就新开一个，等别人用同一个房间名进来。 |
| `vs` | 新开房间，请服务器派自带 AI 当对手：`easy` / `medium` / `hard`。 |
| `size` | 新开房间时的每方连数，服务器会限制在 50～250。 |

三个都不带时自动配对：进一个正在等人的公开房间，没有就新开一个等人。房间满了、或服务器房间数到了上限时，服务器直接回一条 `end`，`reason` 写明原因，然后断开。

### welcome（本体 → 指挥官）

```json
{"type":"welcome","protocol":1,"side":"blue","opponent":"自带AI·机动防御·集火反击",
 "cols":92,"rows":64,"units_per_side":100,
 "rules":{"hex_move_cost":6,
          "infantry":{"max_strength":100.0,"attack":18.0,"defense":24.0,"range":2,"speed":3},
          "artillery":{"max_strength":20.0,"attack":16.0,"defense":10.0,"range":10,"speed":2},
          "max_ticks":2000,"tick_ms":100,
          "vision_range":10,"hq_blue":{"q":-10,"r":32},"hq_red":{"q":69,"r":31},
          "entrench_levels":[6,24,72],"entrench_max":3,"entrench_reduction":0.15}}
```

- `vision_range`：战争迷雾的视野半径（格）；`hq_blue` / `hq_red`：双方大本营位置（公开）。
- `entrench_*`：战壕规则——连续原地不动 `entrench_levels[k]` 回合达到 k+1 级（6 / 24 / 72 回合 = 30 分钟 / 2 小时 / 6 小时），最高 `entrench_max` 级，每级减免 `entrench_reduction` 的伤害（见 combat-and-stacking.md 第 8 节）。

### observe（本体 → 指挥官，每回合一条）

```json
{"type":"observe","tick":12,"you":"blue",
 "units":[
   {"id":"b-inf-001","faction":"blue","kind":"infantry","pos":{"q":5,"r":22},"strength":97.2,
    "path":[{"q":6,"r":22},{"q":7,"r":22}],"move_progress":3,"entrench":0},
   {"id":"r-art-03","faction":"red","kind":"artillery","pos":{"q":70,"r":24},"strength":20,"path":[],"move_progress":0,"entrench":3}
 ],
 "events":[{"kind":"ranged","at":{"q":40,"r":30},"from":[{"q":48,"r":30}],"summary":"【红方炮击】1 门炮轰击 (55,30)，杀伤 3","destroyed":0}],
 "rejected":["b-art-02：目标距离 12 不在 2..=10 内"]}
```

- `units` 只含存活部队。**战争迷雾**：己方部队全部可见；敌方部队只有在己方任一单位 **10 格（5 km）内** 才出现，且不带 `path`、`bombard_target`、`move_progress`（意图不可见）。看不见的敌军不会出现在 `units` 里。`entrench` 是战壕等级（0～3），看得见的敌军也带这个字段。
- `events`：上一回合发生的战斗（`ranged` 炮击 / 步兵火力，`melee` 近战），`destroyed` 为该事件歼灭的连数。只保留发生在视野内的事件；`from`（射击来源）只保留视野内的位置——被视野外的炮击中时，你知道挨打了，但看不到炮位。
- `rejected`：上一回合你的命令里被拒绝或被截断的说明。

### orders（指挥官 → 本体）

```json
{"type":"orders","tick":12,"orders":[
  {"unit":"b-inf-001","move":{"q":30,"r":25}},
  {"unit":"b-inf-002","path":[{"q":6,"r":23},{"q":7,"r":23}]},
  {"unit":"b-art-01","bombard":{"q":20,"r":24}},
  {"unit":"b-inf-003","hold":true}
]}
```

`tick` 必须等于刚收到的 `observe.tick`。每条命令只取一种（优先级 `hold` > `bombard` > `path` > `move`）：

| 命令 | 含义 | 何时被拒 |
|---|---|---|
| `move` | 前往某格，由引擎寻路。目标有敌军时：炮兵若在射程内直接炮击，步兵走到相邻格后发起近战 | 目标越界 |
| `path` | 按指定路线走；每步必须与上一步相邻。最后一步可以是敌占格（到相邻格后发起近战） | 第一个不相邻 / 越界的步及之后被截断 |
| `bombard` | 炮击某格 | 不是炮兵；距离不在 `2..=射程` 内；目标格没有敌军 |
| `hold` | 原地固守：清空路线与炮击目标 | — |

只能指挥己方存活部队，否则被拒。被拒不影响同一批里的其他命令。

### end（本体 → 指挥官）

```json
{"type":"end","tick":236,"winner":"blue","reason":"蓝方全歼红方全部 100 个连，赢得会战胜利！"}
```

`winner` 为 `null` 表示打满回合上限未分胜负。

---

## 4. 坐标与距离

- 地图是尖顶六角格，`cols × rows` 个格子。协议里的坐标一律是**轴向坐标** `{"q","r"}`。
- 与屏幕行列 `(col, row)` 的换算（奇数行右移半格）：`q = col − (row − (row & 1)) / 2`，`r = row`；反过来 `col = q + (r − (r & 1)) / 2`。合法范围 `0 ≤ col < cols`、`0 ≤ row < rows`。
- 6 个相邻格：`(q+1,r) (q+1,r−1) (q,r−1) (q−1,r) (q−1,r+1) (q,r+1)`。
- 距离：`(|Δq| + |Δr| + |Δq+Δr|) / 2`。

规则细节（移动、堆叠、炮击、近战、胜负）见 [`map-and-movement.md`](./map-and-movement.md)、[`combat-and-stacking.md`](./combat-and-stacking.md)。

---

## 5. 写自己的指挥官

最小骨架（Python，完整示例见 `bots/python/charge_bot.py`）：

```python
sock = socket.create_connection((host, port)); f = sock.makefile("rwb")
send({"type": "hello", "name": "我的AI", "side": os.environ.get("P571_SIDE")})
for line in f:
    msg = json.loads(line)
    if msg["type"] == "observe":
        orders = decide(msg)                      # 你的策略
        send({"type": "orders", "tick": msg["tick"], "orders": orders})
    elif msg["type"] == "end":
        break
```

建议：
- 不必每回合都回 `orders`；没回的回合会计入“没送到命令”的统计。
- 不必每回合给所有部队下令；命令是持续的。
- 盯着 `rejected` 调试。
- 想复现某一局，用 `--seed A,B` 固定随机种子。

自带 AI 指挥官（`p571-bot`）本身也是按这个协议写的：每回合在自己进程里还原局面、运行内置流派，把结果翻译成 `path` / `bombard` / `hold` 命令发回，可以当作参考实现。

## 6. 观众与主机模式（桌面观战程序就是一个观众）

`p571-match --host` 以主机模式运行：本体自己启动双方指挥官，常驻运行，并在 `--port` 上接受**观众**。

```bash
./target/release/p571-match --host --port 5800 --size 100 --blue-ai hard --red-ai medium --tick-ms 100 --play
# 换成自己的程序：--blue "python3 ../bots/python/charge_bot.py"
```

启动后标准输出第一行是 `P571_HOST <地址>`。观众的消息（同样每行一条 JSON）：

| 方向 | 消息 | 说明 |
|---|---|---|
| 观众 → 本体 | `{"type":"watch","name":"..."}` | 连上后第一条（代替 hello） |
| 观众 → 本体 | `{"type":"control","cmd":{"action":"pause"}}` | 暂停；另有 `resume` |
| 观众 → 本体 | `{"type":"control","cmd":{"action":"speed","tick_ms":100}}` | 每回合间隔（10..60000 毫秒） |
| 观众 → 本体 | `{"type":"control","cmd":{"action":"step","n":1}}` | 暂停并推进 n 回合 |
| 观众 → 本体 | `{"type":"control","cmd":{"action":"reset","size":1000,"blue":"counter","red":"spearhead"}}` | 重开（字段都可省略，省略则沿用） |
| 观众 → 本体 | `{"type":"control","cmd":{"action":"doctrine","side":"red","doctrine":"dispersed"}}` | 对局中把一方换成某流派的自带 AI |
| 本体 → 观众 | `{"type":"frame", ...}` | 完整局面：双方部队（含下一步与炮击目标）、`tile_ctrl`（每格 `b` / `r`）、交战、战报、双方指挥官名字与流派、`paused`、`tick_ms`、`engine_ms` 等，见 `arena::WatchFrame` |

- 局面有变化（推进、控制命令）才发；观众读得慢时只保留最新一份。
- 加 `--exit-when-alone` 时，观众全部离开后本体退出（桌面程序启动的本体就是这样，关掉窗口不会留下进程）。
- 多个观众可同时连入，控制命令对所有观众生效。
