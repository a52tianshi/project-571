#!/usr/bin/env python3
"""最简单的外部指挥官示例（只用 Python 标准库）：每 5 回合让每个连冲向离自己最近的敌军。

用法（游戏本体会通过环境变量告诉它连哪里、打哪方）：
    p571-match --blue "python3 bots/python/charge_bot.py" --red "p571-bot --doctrine counter"
也可以单独启动：
    P571_ADDR=127.0.0.1:5800 P571_SIDE=red python3 bots/python/charge_bot.py

协议说明见 docs/protocol.md。
"""
import json
import os
import socket
import sys

addr = os.environ.get("P571_ADDR", "127.0.0.1:5800")
host, port = addr.rsplit(":", 1)
side = os.environ.get("P571_SIDE")  # "blue" / "red" / None（不指定）

sock = socket.create_connection((host, int(port)))
stream = sock.makefile("rwb")


def send(msg):
    stream.write((json.dumps(msg, ensure_ascii=False) + "\n").encode("utf-8"))
    stream.flush()


def hex_distance(a, b):
    dq, dr = a["q"] - b["q"], a["r"] - b["r"]
    return (abs(dq) + abs(dr) + abs(dq + dr)) // 2


send({"type": "hello", "name": "Python·冲锋", "side": side})

for raw in stream:
    msg = json.loads(raw)
    if msg["type"] == "welcome":
        print(f"[charge_bot] 我是 {msg['side']}，对手：{msg['opponent']}，地图 {msg['cols']}×{msg['rows']}", file=sys.stderr)
    elif msg["type"] == "observe":
        me = msg["you"]
        mine = [u for u in msg["units"] if u["faction"] == me]
        enemies = [u for u in msg["units"] if u["faction"] != me]
        orders = []
        if enemies and msg["tick"] % 5 == 1:
            for u in mine:
                target = min(enemies, key=lambda e: hex_distance(u["pos"], e["pos"]))
                orders.append({"unit": u["id"], "move": target["pos"]})
        for r in msg["rejected"]:
            print(f"[charge_bot] 被拒：{r}", file=sys.stderr)
        send({"type": "orders", "tick": msg["tick"], "orders": orders})
    elif msg["type"] == "end":
        print(f"[charge_bot] 结束：第 {msg['tick']} 回合，胜方 {msg['winner']}，{msg['reason']}", file=sys.stderr)
        break
