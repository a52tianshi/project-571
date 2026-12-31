"""Project 571 协议的 Python 小工具：收发 protobuf 消息（varint 长度前缀），把增量局面合并成完整局面。

依赖：pip install protobuf（生成代码 p571_pb2.py 已在同目录，由 proto/p571.proto 生成）。

    from p571 import Connection, Hex
    conn = Connection("127.0.0.1:5710")
    conn.hello("我的AI", side="red")
    for msg in conn.messages():
        kind = msg.WhichOneof("msg")
        if kind == "observe":
            state = conn.state          # 已合并的完整局面：state.units 是 {handle: Unit}
            ...
            conn.orders(msg.observe.tick, [conn.move("b-inf-001", Hex(3, 4))])
"""
import os
import socket
from dataclasses import dataclass, field

import p571_pb2 as pb

SIDES = {pb.BLUE: "blue", pb.RED: "red"}


@dataclass(frozen=True)
class Hex:
    q: int
    r: int

    def distance(self, o: "Hex") -> int:
        dq, dr = self.q - o.q, self.r - o.r
        return (abs(dq) + abs(dr) + abs(dq + dr)) // 2


def _hex(h) -> Hex:
    return Hex(h.q, h.r)


def _hexes(lst) -> list:
    qr = list(lst.qr)
    return [Hex(qr[i], qr[i + 1]) for i in range(0, len(qr) - 1, 2)]


# 各兵种组织度上限（满组织度时协议里不发 org 字段）
ORG_MAX = {"infantry": 20.0, "artillery": 10.0, "cavalry": 20.0, "transport": 0.0}
# 各兵种补给上限（运输队是满兵力时的载重，实际随兵力按比例减少；满补给时协议里不发 supply 字段）
SUPPLY_MAX = {"infantry": 100.0, "artillery": 500.0, "cavalry": 150.0, "transport": 500.0}
KINDS = {pb.INFANTRY: "infantry", pb.ARTILLERY: "artillery", pb.CAVALRY: "cavalry", pb.TRANSPORT: "transport"}


@dataclass
class Unit:
    id: str
    faction: str = "blue"  # "blue" / "red"
    kind: str = "infantry"  # "infantry" / "artillery" / "cavalry" / "transport"
    pos: Hex = Hex(0, 0)
    strength: float = 0.0
    path: list = field(default_factory=list)
    bombard_target: object = None
    move_progress: int = 0
    entrench: int = 0
    deployed: bool = False
    org: float = -1.0  # 组织度；-1 = 还没定（首次下发没带 org 表示满，等兵种确定后填满值）
    routing: bool = False  # 溃退中：引擎接管，下命令会被拒收
    supply: object = -1.0  # 补给；None = 看不到（敌军在侦察距离 2 格外）；-1.0 = 还没定（等兵种确定后填满值）


class State:
    """把 Observe 的增量合并成完整局面。"""

    def __init__(self):
        self.ids = {}  # handle -> id
        self.units = {}  # handle -> Unit
        self.tick = 0
        self.you = None
        # 工事（地图属性、有朝向）：{格子序号: [6 个方向的工事数值 0～240]}，只记看见过的；
        # 格子序号 = row * cols + col（偏移坐标），方向顺序同 Hex 邻格 (+1,0) (+1,-1) (0,-1) (-1,0) (-1,+1) (0,+1)
        self.trench = {}

    def apply(self, obs):
        self.tick = obs.tick
        self.you = SIDES.get(obs.you)
        for v in obs.trench:
            self.trench[v >> 48] = [(v >> (8 * d)) & 0xFF for d in range(6)]
        for h in obs.removed:
            self.units.pop(h, None)
        for d in obs.units:
            if d.HasField("id"):
                self.ids[d.handle] = d.id
            u = self.units.get(d.handle)
            if u is None:
                u = self.units[d.handle] = Unit(id=self.ids[d.handle])
            if d.HasField("faction"):
                u.faction = SIDES.get(d.faction, "blue")
            if d.HasField("kind"):
                u.kind = KINDS.get(d.kind, "infantry")
            if d.HasField("pos"):
                u.pos = _hex(d.pos)
            if d.HasField("strength"):
                u.strength = d.strength
            if d.HasField("path"):
                u.path = _hexes(d.path)
            elif d.path_pop:
                u.path = u.path[d.path_pop:]
            if d.HasField("bombard_target"):
                u.bombard_target = _hex(d.bombard_target)
            if d.clear_bombard:
                u.bombard_target = None
            if d.HasField("move_progress"):
                u.move_progress = d.move_progress
            if d.HasField("entrench"):
                u.entrench = d.entrench
            if d.HasField("deployed"):
                u.deployed = d.deployed
            if d.HasField("org"):
                u.org = d.org
            elif u.org < 0:
                u.org = ORG_MAX.get(u.kind, 20.0)
            if d.HasField("routing"):
                u.routing = d.routing
            if d.HasField("supply"):
                u.supply = None if d.supply < 0 else d.supply
            elif u.supply == -1.0:
                u.supply = SUPPLY_MAX.get(u.kind, 100.0)

    def mine(self):
        return [u for u in self.units.values() if u.faction == self.you]

    def enemies(self):
        return [u for u in self.units.values() if u.faction != self.you]


class Connection:
    def __init__(self, addr=None):
        addr = addr or os.environ.get("P571_ADDR", "127.0.0.1:5800")
        host, port = addr.rsplit(":", 1)
        self.sock = socket.create_connection((host, int(port)))
        self.buf = b""
        self.state = State()

    # ---------------- 发送
    def send(self, msg: pb.ClientMsg):
        body = msg.SerializeToString()
        n, head = len(body), bytearray()
        while True:
            b = n & 0x7F
            n >>= 7
            head.append(b | (0x80 if n else 0))
            if not n:
                break
        self.sock.sendall(bytes(head) + body)

    def hello(self, name, side=None, room=None, vs=None, size=None):
        """side: "blue" / "red" / None；room / vs / size 只对对战服务器有效。默认读环境变量 P571_SIDE / P571_ROOM。"""
        side = side or os.environ.get("P571_SIDE")
        room = room or os.environ.get("P571_ROOM") or None
        h = pb.Hello(name=name, side={"blue": pb.BLUE, "red": pb.RED}.get(side, pb.SIDE_NONE))
        if room:
            h.room = room
        if vs:
            h.vs = vs
        if size:
            h.size = size
        self.send(pb.ClientMsg(hello=h))

    def orders(self, tick, orders):
        self.send(pb.ClientMsg(orders=pb.Orders(tick=tick, orders=orders)))

    @staticmethod
    def move(unit, target: Hex) -> pb.Order:
        return pb.Order(unit=unit, move_to=pb.Hex(q=target.q, r=target.r))

    @staticmethod
    def bombard(unit, target: Hex) -> pb.Order:
        return pb.Order(unit=unit, bombard=pb.Hex(q=target.q, r=target.r))

    @staticmethod
    def hold(unit) -> pb.Order:
        return pb.Order(unit=unit, hold=True)

    @staticmethod
    def dig(unit, face: int) -> pb.Order:
        """战壕朝哪面挖：0..5 = 六个方向，-1 = 交回引擎自动。"""
        return pb.Order(unit=unit, dig=face)

    @staticmethod
    def deliver(transport, to: str) -> pb.Order:
        """运输队送货给己方连 to；空字符串 = 交回引擎自动。"""
        return pb.Order(unit=transport, deliver=to)

    # ---------------- 接收
    def _read_varint(self):
        n = shift = i = 0
        while True:
            while i >= len(self.buf):
                chunk = self.sock.recv(65536)
                if not chunk:
                    return None, 0
                self.buf += chunk
            b = self.buf[i]
            n |= (b & 0x7F) << shift
            i += 1
            if not b & 0x80:
                return n, i
            shift += 7

    def recv(self):
        """读一条 ServerMsg；局面会自动合并进 self.state。连接关闭返回 None。"""
        n, head = self._read_varint()
        if n is None:
            return None
        while len(self.buf) < head + n:
            chunk = self.sock.recv(65536)
            if not chunk:
                return None
            self.buf += chunk
        body, self.buf = self.buf[head:head + n], self.buf[head + n:]
        msg = pb.ServerMsg()
        msg.ParseFromString(body)
        if msg.WhichOneof("msg") == "observe":
            self.state.apply(msg.observe)
        return msg

    def messages(self):
        while True:
            m = self.recv()
            if m is None:
                return
            yield m
