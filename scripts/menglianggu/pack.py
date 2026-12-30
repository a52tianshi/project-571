"""孟良崮地图和编制 → rust/src/campaigns/menglianggu.{bin,rs}
用法：python3 pack.py <存放 terrarium 12 级瓦片 x_y.png 的目录>（在 scripts/menglianggu 下运行）
高程：AWS Terrain Tiles。编制里标「估」的人数没有出处，见设计文档第 4 节。"""
import math, sys
import numpy as np
from PIL import Image
TILES = sys.argv[1]
W, N = 117.95, 35.84
C, R = 85, 94
KX, KY = 111.32 * math.cos(math.radians(35.65)), 110.95
DY = .5 * .866
cache = {}
def h(lon, lat):
    n = 2 ** 12
    x = (lon + 180) / 360 * n
    y = (1 - math.asinh(math.tan(math.radians(lat))) / math.pi) / 2 * n
    k = (int(x), int(y))
    if k not in cache:
        cache[k] = np.asarray(Image.open(f'{TILES}/{k[0]}_{k[1]}.png').convert('RGB')).astype(float)
    r, g, b = cache[k][int(y % 1 * 256), int(x % 1 * 256)]
    return r * 256 + g + b / 256 - 32768
G = np.zeros((R, C), np.uint8)
for r in range(R):
    for c in range(C):
        lon, lat = W + (c + .5 * (r & 1) + .5) * .5 / KX, N - (r + .5) * DY / KY
        m = np.median([h(lon + dx / KX, lat + dy / KY) for dx in (-.15, 0, .15) for dy in (-.15, 0, .15)])
        G[r, c] = round(max(0, m) / 10)
def cell(lon, lat):
    r = int((N - lat) * KY / DY)
    return int((lon - W) * KX / .5 - .5 * (r & 1)), r
PLACES = [(n, *cell(*p)) for n, p in {
    '孟良崮': (118.196, 35.577), '垛庄': (118.159, 35.545), '坦埠': (118.218, 35.8), '旧寨': (118.11, 35.752),
    '马牧池': (118.267, 35.661), '岸堤': (118.21, 35.665), '桃墟': (118.019, 35.623), '界牌': (118.09, 35.586),
    '依汶': (118.342, 35.613), '孙祖': (118.329, 35.52)}.items()]
P = {n: (c, r) for n, c, r in PLACES}
ground = np.zeros((R, C), np.uint8)
ground[G >= 35] = 7                      # 350 米以上当裸岩
for n in P:
    if n != '孟良崮':
        ground[P[n][1], P[n][0]] = 3     # 镇子
open('../../rust/src/campaigns/menglianggu.bin', 'wb').write(G.tobytes() + ground.tobytes())
# ---- 编制：（方, 兵种, 数量, 编号, 名字, 列, 行, 天, 时, 防区）
T0, T1 = (1, 19), (2, 5)
g = []
def corps(no, name, divs, spots, when):
    """一个纵队：3 师 × 3 团 × 15 连 + 6 个炮兵连 + 10 个运输队，约 2.2 万人"""
    for d, (dn, (c, r)) in enumerate(zip(divs, spots)):
        for t in range(3):
            g.append(('R', 'INF', 15, f'r{no}-{d+1}{t+1}-', f'{name}{dn}师{t+1}团', c + (t - 1) * 4, r, *when, 0))
    c, r = spots[1]
    g.append(('R', 'ART', 6, f'r{no}-art-', f'{name}炮兵', c, r, *when, 0))
    g.append(('R', 'TRN', 10, f'r{no}-trn-', f'{name}运输队', c, r, *when, 0))
# 开战时：4、9 纵正面，1 纵西侧，8 纵东侧；6 纵 14 日 05:00 从西南进图
corps('04', '4纵', ['10', '11', '12'], [(28, 17), (36, 13), (42, 15)], T0)
corps('09', '9纵', ['25', '26', '27'], [(50, 13), (56, 14), (62, 17)], T0)
corps('01', '1纵', ['1', '2', '3'], [(22, 24), (16, 27), (10, 24)], T0)
corps('08', '8纵', ['22', '23', '24'], [(66, 24), (72, 26), (77, 23)], T0)
corps('06', '6纵', ['16', '17', '18'], [(8, 86), (14, 89), (22, 90)], T1)
# 阻援（图内部分，估）
for d, (n, c, r) in enumerate([('4', 72, 36), ('5', 76, 40), ('6', 79, 34)]):
    g.append(('R', 'INF', 30, f'r02-{d+1}-', f'2纵{n}师', c, r, *T0, 0))
for d, (n, c, r) in enumerate([('19', 80, 48), ('20', 81, 54), ('21', 80, 43)]):
    g.append(('R', 'INF', 30, f'r07-{d+1}-', f'7纵{n}师', c, r, *T0, 0))
g.append(('R', 'INF', 20, 'r90-', '鲁南军区', 5, 90, *T1, 0))
# 整编 74 师：前锋在坦埠以南约 6 公里
for b, (n, pts) in enumerate([('51', ((40, 25), (44, 26))), ('58', ((50, 26), (54, 28))), ('57', ((45, 33), (50, 35)))]):
    for t, (c, r) in enumerate(pts):
        num = {'51': ('151', '153'), '57': ('169', '171'), '58': ('172', '174')}[n][t]
        g.append(('B', 'INF', 22, f'b74-{b+1}{t+1}-', f'74师{n}旅{num}团', c, r, *T0, 0))
g += [('B', 'INF', 26, 'b74-41-', '74师直属队', 46, 40, *T0, 0), ('B', 'INF', 24, 'b74-42-', '74师辎重、工兵', 44, 56, *T0, 0),
      ('B', 'ART', 12, 'b74-art-', '74师炮兵', 47, 37, *T0, 0), ('B', 'TRN', 10, 'b74-trn-', '74师运输队', 44, 50, *T0, 0),
      ('B', 'INF', 14, 'b74-57-', '83师57团', 38, 73, *T0, 0)]
# 整编 25 师（估）、83 师（估）
for b, (n, c, r) in enumerate([('40', 27, 42), ('108', 20, 47), ('148', 14, 53)]):
    for t in range(2):
        g.append(('B', 'INF', 15, f'b25-{b+1}{t+1}-', f'25师{n}旅{t+1}团', c + t * 5, r, *T0, 0))
g += [('B', 'ART', 6, 'b25-art-', '25师炮兵', 14, 55, *T0, 0), ('B', 'TRN', 8, 'b25-trn-', '25师运输队', 12, 56, *T0, 0)]
for t, (n, c, r) in enumerate([('63旅187团', 61, 38), ('63旅189团', 63, 43), ('19旅56团', 52, 84), ('44旅132团', 58, 88)]):
    g.append(('B', 'INF', 13, f'b83-{t+1}-', f'83师{n}', c, r, *T0, 0))
g += [('B', 'ART', 4, 'b83-art-', '83师炮兵', 54, 90, *T0, 0), ('B', 'TRN', 6, 'b83-trn-', '83师运输队', 55, 91, *T0, 0)]
# 后来的援军（估）：15 日起从图边进来
g += [('B', 'INF', 30, 'b65-', '65师一部', 1, 45, 3, 6, 0), ('B', 'INF', 25, 'b07-', '7军一部', 83, 80, 3, 12, 0), ('B', 'INF', 25, 'b48-', '48师一部', 83, 88, 3, 12, 0)]
men = {}
for x in g:
    m = x[2] * (100 if x[1] == 'ART' else 150)
    k = x[0] + ('运' if x[1] == 'TRN' else '')
    a = men.setdefault(k, [0, 0]); a[0] += x[2]; a[1] += m
print('牌子、人数', men, '合计', sum(v[0] for v in men.values()))
print('海拔', int(G.min()) * 10, int(G.max()) * 10, '裸岩格', int((ground == 7).sum())); print(P)
rows = ''.join(f'    Group {{ tick: hm({d}, {h_}), faction: {f}, kind: {k}, n: {n}, strength: 100.0, id: "{i}", name: "{nm}", at: ({c}, {r}), zone: {z} }},\n' for f, k, n, i, nm, c, r, d, h_, z in g)
pl = ', '.join(f'("{n}", {c}, {r})' for n, c, r in PLACES)
open('../../rust/src/campaigns/menglianggu.rs', 'w').write(f'''//! 由 scripts/menglianggu/pack.py 生成，不要手改。
use super::*;

pub const PLACES: &[(&str, i32, i32)] = &[{pl}];
pub const DATA: &[u8] = include_bytes!("menglianggu.bin");
pub const GROUPS: &[Group] = &[
{rows}];
''')
