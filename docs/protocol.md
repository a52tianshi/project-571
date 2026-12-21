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

`p571-match` 参数：`--port`（`0` 表示随机端口）、`--size` 每方连数（默认 100）、`--max-ticks`（默认 2000）、`--timeout-ms` 每回合等命令的时限（默认 2000）、`--seed A,B` 固定随机种子（可复现）、`--blue` / `--red` 自动启动的指挥官命令。

用 `--blue` / `--red` 启动的进程会拿到两个环境变量：`P571_ADDR`（要连的地址，如 `127.0.0.1:58425`）和 `P571_SIDE`（`blue` / `red`）。

自带流派（`p571-bot --doctrine`）：`balanced` 均衡、`spearhead` 弱点突破、`dispersed` 分散、`attrition` 消耗、`counter` 机动防御。

---

## 2. 一局的流程

```
指挥官 → 本体   {"type":"hello", ...}            连上后第一条
本体 → 指挥官   {"type":"welcome", ...}          两人都连上后各发一条
循环每回合：
  本体 → 双方   {"type":"observe", "tick":N, ...}   同时发
  双方 → 本体   {"type":"orders",  "tick":N, ...}   各自回，同一个截止时间
  本体：先执行双方命令（只改各自部队的路线 / 目标），再推进一回合
本体 → 双方     {"type":"end", ...}              分出胜负或达到回合上限
```

推进节奏有两种，由游戏本体决定，指挥官的写法完全一样：

- **锁步**（`p571-match` 不带 `--tick-ms` 时，默认）：每回合双方看到同一个局面，本体等双方都回了 `orders`（或到 `--timeout-ms` 时限）才推进。迟到的旧回合命令会被丢弃。结果可复现，适合批量跑统计。
- **实时**（`p571-match --tick-ms N`，以及网页观战）：本体按固定节奏推进，**不等任何一方**。每回合先执行已经送到的全部命令（按到达顺序，后到的覆盖先到的），再推进、立刻发出新局面。命令晚了就晚几回合生效，**AI 慢是 AI 自己的问题**：
  - 对方还没读完上一份局面时，本体会跳过这一份（不阻塞自己），等它读完再发最新的；
  - `path` 命令迟到时，若部队已沿这条路线走了几步，会自动跳过已走过的那一段；
  - 结束时会报告每一方“命令平均晚几回合生效、最多晚几回合、跳过了几份局面”。
  - 建议：每次读到局面时，先把缓冲里积压的局面都读掉、只处理最新一份（自带的 `p571-bot` 就是这样做的）。
- **命令是持续的**：部队会一直沿着已下达的路线走、一直炮击已指定的目标，直到你改变它。每回合可以只给需要调整的部队下令，也可以发空列表。
- 每条消息是**一行** JSON（UTF-8），以 `\n` 结尾。

---

## 3. 消息格式

### hello（指挥官 → 本体）

```json
{"type":"hello","name":"我的AI","side":"blue"}
```

`side` 可省略或为 `null`，表示不挑阵营。两人都要求同一方时先到先得，另一人补位。

### welcome（本体 → 指挥官）

```json
{"type":"welcome","protocol":1,"side":"blue","opponent":"自带AI·机动防御·集火反击",
 "cols":92,"rows":64,"units_per_side":100,
 "rules":{"hex_move_cost":6,
          "infantry":{"max_strength":100.0,"attack":18.0,"defense":24.0,"range":2,"speed":3},
          "artillery":{"max_strength":20.0,"attack":16.0,"defense":10.0,"range":10,"speed":2},
          "max_ticks":2000,"order_timeout_ms":2000}}
```

### observe（本体 → 指挥官，每回合一条）

```json
{"type":"observe","tick":12,"you":"blue",
 "units":[
   {"id":"b-inf-001","faction":"blue","kind":"infantry","pos":{"q":5,"r":22},"strength":97.2,
    "path":[{"q":6,"r":22},{"q":7,"r":22}],"move_progress":3},
   {"id":"r-art-03","faction":"red","kind":"artillery","pos":{"q":70,"r":24},"strength":20,"path":[],"move_progress":0}
 ],
 "events":[{"kind":"ranged","at":{"q":40,"r":30},"from":[{"q":48,"r":30}],"summary":"【红方炮击】1 门炮轰击 (55,30)，杀伤 3","destroyed":0}],
 "rejected":["b-art-02：目标距离 12 不在 2..=10 内"]}
```

- `units` 只含存活部队。**双方都能看到全部部队的位置与兵力**（暂无战争迷雾）；只有**己方**部队带 `path`、`bombard_target`、`move_progress`，敌方部队的这几项为空（意图不可见）。
- `events`：上一回合发生的战斗（`ranged` 炮击 / 步兵火力，`melee` 近战），`destroyed` 为该事件歼灭的连数。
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
- 每回合都要回 `orders`（哪怕是空列表），否则会记超时。
- 不必每回合给所有部队下令；命令是持续的。
- 盯着 `rejected` 调试。
- 想复现某一局，用 `--seed A,B` 固定随机种子。

自带 AI 指挥官（`p571-bot`）本身也是按这个协议写的：每回合在自己进程里还原局面、运行内置流派，把结果翻译成 `path` / `bombard` / `hold` 命令发回，可以当作参考实现。

## 6. 网页观战（Rust 版服务，端口 5711）

网页玩法和以前一样：选好蓝红双方的 AI 流派，开始后观战；也可以人打 AI。区别在于背后的机制：

- **AI 打 AI**：开局时服务会为蓝红双方各启动一个 `p571-bot` 进程（带你选的流派），它们按本协议连入、下令；
- **人打 AI**：蓝方由网页玩家直接操作，红方是一个 `p571-bot` 进程；
- 网页上的暂停 / 倍速 / 单步，控制的是游戏本体何时推进下一回合；网页观战用**实时**节奏：本体不等指挥官进程，它们慢了命令就晚几回合生效；
- 对局中切换流派 = 关掉该方旧进程、换一个新流派的进程接入；重开新局时旧进程随之关闭；
- 战报里会记录每个指挥官进程的进程号与连接地址。

服务要求 `p571-bot` 与 `project571-rs` 在同一目录（`cargo build --release` 会一起生成）。Go 版服务（5710）仍是旧的“引擎内置 AI”模式。

