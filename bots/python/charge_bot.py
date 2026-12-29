#!/usr/bin/env python3
"""最简单的外部指挥官示例：每 5 回合让每个连冲向离自己最近的敌军；一个敌人都看不见时向敌方大本营推进。

依赖：pip install protobuf（协议是 protobuf，收发与增量合并见同目录的 p571.py）。

用法（游戏本体会通过环境变量告诉它连哪里、打哪方）：
    p571-match --blue "python3 bots/python/charge_bot.py" --red "p571-bot --doctrine counter"
也可以单独启动：
    P571_ADDR=127.0.0.1:5800 P571_SIDE=red python3 bots/python/charge_bot.py
连 571 对战服务器，跟服务器的合围歼灭 AI 打：
    P571_ADDR=157.10.162.210:5710 python3 bots/python/charge_bot.py --vs encircle

协议说明见 docs/protocol.md。
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from p571 import Connection, Hex, SIDES  # noqa: E402

vs = sys.argv[sys.argv.index("--vs") + 1] if "--vs" in sys.argv else None
conn = Connection()
conn.hello("Python·冲锋", vs=vs)
enemy_hq = None

for msg in conn.messages():
    kind = msg.WhichOneof("msg")
    if kind == "welcome":
        w = msg.welcome
        me = SIDES[w.side]
        hq = w.rules.hq_red if me == "blue" else w.rules.hq_blue
        enemy_hq = Hex(hq.q, hq.r)
        print(f"[charge_bot] 我是 {me}，对手：{w.opponent}，地图 {w.cols}×{w.rows}", file=sys.stderr)
    elif kind == "observe":
        obs, st = msg.observe, conn.state
        mine, enemies = st.mine(), st.enemies()
        orders = []
        if obs.tick % 5 == 1:
            for u in mine:
                target = min(enemies, key=lambda e: u.pos.distance(e.pos)).pos if enemies else enemy_hq
                orders.append(conn.move(u.id, target))
        for r in obs.rejected:
            print(f"[charge_bot] 被拒：{r}", file=sys.stderr)
        conn.orders(obs.tick, orders)
    elif kind == "end":
        e = msg.end
        print(f"[charge_bot] 结束：第 {e.tick} 回合，胜方 {SIDES.get(e.winner, '无')}，{e.reason}", file=sys.stderr)
        break
