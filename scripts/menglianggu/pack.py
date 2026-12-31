"""孟良崮地图和编制 → rust/src/campaigns/menglianggu.{bin,rs}
用法：python3 pack.py <存放 terrarium 12 级瓦片 x_y.png 的目录>（在 scripts/menglianggu 下运行）
高程：AWS Terrain Tiles。编制里标「估」的人数没有出处，见设计文档第 4 节。"""
import math, sys
import numpy as np
from PIL import Image
TILES = sys.argv[1]
KX, KY = 111.32 * math.cos(math.radians(35.65)), 110.95
DY = .5 * .866
DC, DR = 46, 30                          # 第一版小地图（左上角 117.95, 35.84）往西、往北扩的格数
W, N = 117.95 - DC * .5 / KX, 35.84 + DR * DY / KY
C, R = 156, 188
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
    '依汶': (118.342, 35.613), '孙祖': (118.329, 35.52), '蒙阴': (117.946, 35.72), '新泰': (117.762, 35.909), '常路': (117.851, 35.808),
    '青驼寺': (118.279, 35.404), '河阳': (118.45, 35.40), '汤头': (118.52, 35.27), '沂南': (118.46, 35.55), '铜石': (117.765, 35.405)}.items()]
P = {n: (c, r) for n, c, r in PLACES}
ground = np.zeros((R, C), np.uint8)
ground[G >= 35] = 7                      # 350 米以上当裸岩
for n in P:
    if n != '孟良崮':
        ground[P[n][1], P[n][0]] = 3     # 镇子
open('../../rust/src/campaigns/menglianggu.bin', 'wb').write(G.tobytes() + ground.tobytes())
# ---- 编制：（方, 兵种, 数量, 编号, 名字, 列, 行, 天, 时, 防区）
T0 = (1, 19)
WAVES = (0, 24, 44)                      # 主攻纵队的三个师依次晚到几小时（拟）：史实里 15 日下午才总攻
g = []
def o(c, r):
    """第一版小地图上的列、行 → 现在的列、行"""
    return c + DC, r + DR
def corps(no, name, divs, spots, when, late=(0, 0, 0)):
    """一个纵队：3 师 × 3 团 × 15 连 + 6 个炮兵连 + 10 个运输队，约 2.2 万人"""
    for d, (dn, (c, r)) in enumerate(zip(divs, spots)):
        h = when[1] + late[d]
        at = (when[0] + h // 24, h % 24)
        for t in range(3):
            g.append(('R', 'INF', 15, f'r{no}-{d+1}{t+1}-', f'{name}{dn}师{t+1}团', c + (t - 1) * 4, r, *at, 0))
    c, r = spots[1]
    g.append(('R', 'ART', 6, f'r{no}-art-', f'{name}炮兵', c, r, *when, 0))
    g.append(('R', 'TRN', 10, f'r{no}-trn-', f'{name}运输队', c, r, *when, 0))
# 主攻。开战时：4、9 纵正面，1 纵西侧（3 师挡蒙阴的 65 师），8 纵东侧；6 纵从铜石赶来，还在垛庄西南 20 多公里
corps('04', '4纵', ['10', '11', '12'], [o(28, 17), o(36, 13), o(42, 15)], T0, WAVES)
corps('09', '9纵', ['25', '26', '27'], [o(50, 13), o(56, 14), o(62, 17)], T0, WAVES)
corps('01', '1纵', ['1', '2', '3'], [o(22, 24), o(16, 27), o(10, 24)], T0, (0, 24, 0))
corps('08', '8纵', ['22', '23', '24'], [o(66, 24), o(72, 26), o(77, 23)], T0, WAVES)
corps('06', '6纵', ['16', '17', '18'], [cell(117.93, 35.47), cell(117.95, 35.44), cell(117.99, 35.45)], T0, WAVES)
# 阻援：3 纵在新泰—蒙阴公路挡 11 师，2、7 纵在青驼寺以北挡 83 师、7 军、48 师，10 纵跟着 5 军南下
corps('03', '3纵', ['7', '8', '9'], [cell(117.83, 35.85), cell(117.87, 35.82), cell(117.91, 35.85)], T0)
corps('02', '2纵', ['4', '5', '6'], [cell(118.24, 35.47), cell(118.29, 35.465), cell(118.34, 35.47)], T0)
corps('07', '7纵', ['19', '20', '21'], [cell(118.39, 35.47), cell(118.44, 35.48), cell(118.49, 35.47)], T0)
corps('10', '10纵', ['28', '29', '30'], [(28, 3), (36, 3), (44, 3)], (3, 6))
g.append(('R', 'INF', 20, 'r90-', '鲁南军区', *cell(117.98, 35.40), *T0, 0))
# 整编 74 师：前锋在坦埠以南约 6 公里
for b, (n, pts) in enumerate([('51', ((40, 25), (44, 26))), ('58', ((50, 26), (54, 28))), ('57', ((45, 33), (50, 35)))]):
    for t, (c, r) in enumerate(pts):
        num = {'51': ('151', '153'), '57': ('169', '171'), '58': ('172', '174')}[n][t]
        g.append(('B', 'INF', 22, f'b74-{b+1}{t+1}-', f'74师{n}旅{num}团', *o(c, r), *T0, 0))
g += [('B', 'INF', 26, 'b74-41-', '74师直属队', *o(46, 40), *T0, 0), ('B', 'INF', 24, 'b74-42-', '74师辎重、工兵', *o(44, 56), *T0, 0),
      ('B', 'ART', 12, 'b74-art-', '74师炮兵', *o(47, 37), *T0, 0), ('B', 'TRN', 10, 'b74-trn-', '74师运输队', *o(44, 50), *T0, 0),
      ('B', 'INF', 14, 'b74-57-', '83师57团', *o(38, 73), *T0, 0)]
def division(no, name, brigades, spots, when, art=3, trn=4):
    """援军一个整编师：每旅 2 团 × 16 连 + 3 个炮兵连 + 4 个运输队，约 5700 人（43 个旅约 25 万人的平均数）"""
    for b, (n, (c, r)) in enumerate(zip(brigades, spots)):
        for t in range(2):
            g.append(('B', 'INF', 16, f'b{no}-{b+1}{t+1}-', f'{name}{n}{t+1}团', c + t * 5, r, *when, 0))
    c, r = spots[0]
    g.append(('B', 'ART', art * len(brigades), f'b{no}-art-', f'{name}炮兵', c, r + 2, *when, 0))
    g.append(('B', 'TRN', trn * len(brigades), f'b{no}-trn-', f'{name}运输队', c, r + 2, *when, 0))
division('25', '25师', ['40旅', '108旅', '148旅'], [o(14, 53), o(20, 47), o(25, 43)], T0)
division('65', '65师', ['154旅', '160旅', '187旅'], [cell(117.93, 35.72), cell(117.94, 35.70), cell(117.90, 35.71)], T0)
division('11', '11师', ['11旅', '18旅', '118旅'], [cell(117.76, 35.905), cell(117.77, 35.89), cell(117.74, 35.89)], T0)
division('07', '7军', ['171师', '172师'], [cell(118.44, 35.40), cell(118.49, 35.41)], T0)
division('48', '48师', ['138旅', '174旅', '176旅'], [cell(118.50, 35.27), cell(118.50, 35.30), cell(118.46, 35.29)], T0)
# 83 师：2 个团跟在 74 师右后，其余在青驼寺；57 团算在被围部队里
for t, (n, c, r) in enumerate([('63旅187团', *o(61, 38)), ('63旅189团', *o(63, 43)), ('19旅55团', *cell(118.25, 35.41)), ('19旅56团', *cell(118.28, 35.41)), ('44旅131团', *cell(118.31, 35.41))]):
    g.append(('B', 'INF', 16, f'b83-{t+1}-', f'83师{n}', c, r, *T0, 0))
g += [('B', 'ART', 8, 'b83-art-', '83师炮兵', *cell(118.28, 35.39), *T0, 0), ('B', 'TRN', 12, 'b83-trn-', '83师运输队', *cell(118.28, 35.385), *T0, 0)]
# 从图外赶来（到达时刻是推测）：20 师自大汶口向蒙阴，5 军自莱芜南下
division('20', '20师', ['133旅', '134旅'], [(4, 50), (4, 56)], (3, 6))
division('05', '5军', ['45师', '96师', '200师'], [(4, 3), (6, 6), (14, 3)], (3, 12))
DEPOTS = [('B', 'b74-', '垛庄', P['垛庄']), ('B', 'b25-', '桃墟', o(11, 55)), ('B', 'b65-', '蒙阴', P['蒙阴']), ('B', 'b20-', '蒙阴', P['蒙阴']),
          ('B', 'b11-', '新泰', P['新泰']), ('B', 'b05-', '新泰', P['新泰']), ('B', 'b83-', '青驼寺', P['青驼寺']), ('B', 'b07-', '河阳', P['河阳']), ('B', 'b48-', '汤头', P['汤头']),
          ('R', '', '坦埠', o(48, 10)), ('R', '', '西北兵站', o(12, 20)), ('R', '', '东北兵站', o(80, 25)), ('R', '', '西南兵站', cell(117.92, 35.43)),
          ('R', '', '新蒙兵站', cell(117.93, 35.87)), ('R', '', '沂南兵站', P['沂南'])]
HQ = [o(44, 67), o(48, 5)]
men = {}
for x in g:
    m = x[2] * (100 if x[1] == 'ART' else 150)
    k = x[0] + ('运' if x[1] == 'TRN' else '')
    a = men.setdefault(k, [0, 0]); a[0] += x[2]; a[1] += m
print('牌子、人数', men, '合计', sum(v[0] for v in men.values()))
print('海拔', int(G.min()) * 10, int(G.max()) * 10, '裸岩格', int((ground == 7).sum())); print(P)
rows = ''.join(f'    Group {{ tick: hm({d}, {h_}), faction: {f}, kind: {k}, n: {n}, strength: 100.0, id: "{i}", name: "{nm}", at: ({c}, {r}), zone: {z} }},\n' for f, k, n, i, nm, c, r, d, h_, z in g)
dp = ''.join(f'    Depot {{ faction: {f}, prefix: "{p}", name: "{n}", at: ({a[0]}, {a[1]}) }},\n' for f, p, n, a in DEPOTS)
pl = ', '.join(f'("{n}", {c}, {r})' for n, c, r in PLACES)
open('../../rust/src/campaigns/menglianggu.rs', 'w').write(f'''//! 由 scripts/menglianggu/pack.py 生成，不要手改。
use super::*;

pub const PLACES: &[(&str, i32, i32)] = &[{pl}];
pub const DATA: &[u8] = include_bytes!("menglianggu.bin");
pub const HQ: [(i32, i32); 2] = [{HQ[0]}, {HQ[1]}];
/// 垛庄以外的补给点都是推测。
pub const DEPOTS: &[Depot] = &[
{dp}];
pub const GROUPS: &[Group] = &[
{rows}];
''')
