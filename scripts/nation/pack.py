"""全国地图（500 米一格）→ rust/data/china.map（gzip，不进 git）
顺序：pack.py → town.py（只有换了县表才要，之后重跑 pack.py）→ relief.py（对齐海岸和大湖、做 3D 细地形）→ border.py（县界）。
三省图（three = 浙江、江西、福建）最后再跑 embed.py，把浙江图原样贴进去。
用法：python3 -I pack.py <china|zhejiang|three> <瓦片目录：terrarium x_y.png，全国用 8 级、浙江用 10 级> <Natural Earth geojson 目录> <输出文件> <预览图，不要写 -> [numpy、PIL 所在目录]
文件内容（gzip 之后）：列 u32、行 u32、每格海拔（10 米一档，2540 米以上封顶）、每格地面、
  再跟一段 JSON：城市 [名字, 列, 行]、人力点 [县名, 列, 行, 人口（万）, 地级市]、工业点 [地级市, 列, 行, GDP（亿元）]、大河和铁路折线（格子坐标）。
cities.json：地级市的人口、GDP（以 2022 年为主，少数省是 2021、2023 年），来自维基百科；台湾没有分县市 GDP，按人口摊。
counties.json：每个县的 2020 年普查人口，来自 citypopulation.de；相距不到 10 公里的市辖区并成一个“市区”。坐标来自阿里 DataV。
数据：AWS Terrain Tiles（高程）、Natural Earth（海岸、国界、河流、今天的铁路，公有领域）。投影：Albers 等积。"""
import sys, os, json, math, gzip, struct
for p in sys.argv[6:]:
    sys.path.append(p)
import numpy as np
from PIL import Image, ImageDraw
Image.MAX_IMAGE_PIXELS = None
AREA, TILES, NE, OUT, PREVIEW = sys.argv[1:6]
PROVS = {'zhejiang': [('CN-ZJ', '浙江省')], 'three': [('CN-ZJ', '浙江省'), ('CN-JX', '江西省'), ('CN-FJ', '福建省')]}.get(AREA)
ZHE = PROVS is not None
Z = 10 if ZHE else 8; N = 2 ** Z
P1, P2, P0, L0 = [math.radians(v) for v in (25, 47, 35, 105)]
NN = (math.sin(P1) + math.sin(P2)) / 2
CC = math.cos(P1) ** 2 + 2 * NN * math.sin(P1)
RE = 6371.0
R0 = RE * math.sqrt(CC - 2 * NN * math.sin(P0)) / NN
def fwd(lon, lat):
    lon, lat = np.radians(lon), np.radians(lat)
    r = RE * np.sqrt(CC - 2 * NN * np.sin(lat)) / NN; t = NN * (lon - L0)
    return r * np.sin(t), R0 - r * np.cos(t)
DX, DY = .5, .5 * math.sqrt(3) / 2
def load(n): return json.load(open(f'{NE}/{n}.json'))['features']
def rings(g): return [g['coordinates']] if g['type'] == 'Polygon' else g['coordinates']
CN = [f for f in load('ne_10m_admin_1_states_provinces') if f['properties'].get('iso_3166_2') in [p[0] for p in PROVS]] if ZHE else [f for f in load('ne_10m_admin_0_countries') if f['properties'].get('ADM0_A3') in ('CHN', 'TWN', 'HKG', 'MAC')]
assert CN, '没找到边界'
# 北纬 18 度以南的小岛不要，不然外框要多出一大截
def keep(po): return max(a[1] for a in po[0]) > 18.1
pts = np.concatenate([np.array(po[0])[:, :2] for f in CN for po in rings(f['geometry']) if keep(po)])
x, y = fwd(pts[:, 0], pts[:, 1])
X0, X1, Y0, Y1 = x.min() - 5, x.max() + 5, y.min() - 5, y.max() + 5
inner = None
if AREA == 'three':                      # 格子和浙江图对齐：浙江图的左上角落在这张图的 inner 格
    q = np.concatenate([np.array(po[0])[:, :2] for f in CN if f['properties']['iso_3166_2'] == 'CN-ZJ' for po in rings(f['geometry']) if keep(po)]); u, v = fwd(q[:, 0], q[:, 1])
    inner = [math.ceil((u.min() - 5 - X0) / DX), 2 * math.ceil((Y1 - v.max() - 5) / DY / 2)]
    X0, Y1 = u.min() - 5 - inner[0] * DX, v.max() + 5 + inner[1] * DY
C, R = int((X1 - X0) / DX), int((Y1 - Y0) / DY) // 2 * 2
print('格数', C, R, C * R)
def grid(lon, lat):
    x, y = fwd(np.asarray(lon, float), np.asarray(lat, float))
    return (x - X0) / DX, (Y1 - y) / DY
im = Image.new('L', (C, R), 0); d = ImageDraw.Draw(im)
for f in CN:
    for po in rings(f['geometry']):
        if keep(po):
            for k, ring in enumerate(po):
                a = np.array(ring)[:, :2]; c, r = grid(a[:, 0], a[:, 1])
                d.polygon(list(zip(c.tolist(), r.tolist())), fill=0 if k else 1)
cn = np.asarray(im) > 0
im = Image.new('L', (C, R), 0); d = ImageDraw.Draw(im)
for f in load('ne_10m_land'):
    for po in rings(f['geometry']):
        a = np.array(po[0])[:, :2]
        if a[:, 0].max() < 65 or a[:, 0].min() > 145 or a[:, 1].max() < 10: continue
        c, r = grid(np.clip(a[:, 0], 55, 155), np.clip(a[:, 1], 0, 70)); d.polygon(list(zip(c.tolist(), r.tolist())), fill=1)
land = np.asarray(im) > 0
WATER, CITY, OUTSIDE = 1, 2, 8
ground = np.where(cn, 0, np.where(land, OUTSIDE, WATER)).astype(np.uint8)
fs = [tuple(map(int, f[:-4].split('_'))) for f in os.listdir(TILES) if f.endswith('.png')]
x0, y0 = min(f[0] for f in fs), min(f[1] for f in fs); x1, y1 = max(f[0] for f in fs), max(f[1] for f in fs)
M = np.zeros(((y1 - y0 + 1) * 256, (x1 - x0 + 1) * 256), np.float32)
for a, b in fs:
    t = np.asarray(Image.open(f'{TILES}/{a}_{b}.png').convert('RGB')).astype(np.float32)
    M[(b - y0) * 256:(b - y0 + 1) * 256, (a - x0) * 256:(a - x0 + 1) * 256] = t[..., 0] * 256 + t[..., 1] + t[..., 2] / 256 - 32768
if ZHE:                                  # 10 级瓦片约 130 米一个像素：先抹平到格子大小，不然单个陡点会被当成整格
    for ax in (0, 1):
        M = (M + np.roll(M, 1, ax) + np.roll(M, -1, ax)) / 3
H = np.zeros((R, C), np.uint8)
for s in range(0, R, 400):
    rr = np.arange(s, min(R, s + 400))[:, None]
    X = X0 + (np.arange(C)[None, :] + .5 + .5 * (rr & 1)) * DX; Y = np.broadcast_to(Y1 - (rr + .5) * DY, X.shape)
    q = np.hypot(X, R0 - Y); lat = np.arcsin(np.clip((CC - (q * NN / RE) ** 2) / (2 * NN), -1, 1)); lon = L0 + np.arctan2(X, R0 - Y) / NN
    px = ((np.degrees(lon) + 180) / 360 * N - x0) * 256 - .5; py = ((1 - np.arcsinh(np.tan(lat)) / math.pi) / 2 * N - y0) * 256 - .5
    px = np.clip(px, 0, M.shape[1] - 2); py = np.clip(py, 0, M.shape[0] - 2); i, j = px.astype(int), py.astype(int); u, v = px - i, py - j
    z = (M[j, i] * (1 - u) + M[j, i + 1] * u) * (1 - v) + (M[j + 1, i] * (1 - u) + M[j + 1, i + 1] * u) * v
    H[s:s + 400] = np.clip(np.round(z / 10), 0, 254)
H[ground == WATER] = 0
# 城市表：[名字, 经度, 纬度, 人口（万，2020 年普查）, GDP（亿元，约 2022 年）, 省]
HERE = os.path.dirname(os.path.abspath(__file__))
CITIES, COUNTIES = [json.load(open(os.path.join(HERE, n))) for n in ('cities.json', 'counties.json')]
if ZHE: CITIES, COUNTIES = [[c for p in PROVS for c in t if c[5] == p[1]] for t in (CITIES, COUNTIES)]
def land_near(c, r):
    """离 (c, r) 最近的陆地格。"""
    for k in range(0, 60):
        w = [(abs(a) + abs(b), a, b) for a in range(-k, k + 1) for b in range(-k, k + 1) if max(abs(a), abs(b)) == k and 0 <= c + a < C and 0 <= r + b < R and ground[r + b, c + a] in (0, CITY)]
        if w: return c + min(w)[1], r + min(w)[2]
    raise SystemExit(f'附近没有陆地 {c} {r}')
def patch(c, r, k):
    for dr in range(-k, k + 1):
        for dc in range(-k, k + 1):
            if dr * dr + dc * dc <= k * k and 0 <= r + dr < R and 0 <= c + dc < C and ground[r + dr, c + dc] == 0: ground[r + dr, c + dc] = CITY
# 人力点 = 每个县（人口）；工业点 = 每个地级市（GDP），放在城外 5～7 公里、最平的陆地上（位置是摆出来的，不是真实工业区）
cities, works, counties = [], [], []
for n, lon, lat, pop, gdp, _ in CITIES:
    c, r = grid(lon, lat); c, r = land_near(int(c - .5 * (int(r) & 1)), int(r)); cities.append([n, c, r])
    spots = [(abs(int(H[r + b, c + a]) - int(H[r, c])), a, b) for a in range(-14, 15) for b in range(-16, 17)
             if 100 <= a * a + b * b * .75 <= 196 and 0 <= c + a < C and 0 <= r + b < R and ground[r + b, c + a] == 0]
    _, a, b = min(spots) if spots else (0, 1, 0)
    patch(c + a, r + b, 1); works.append([n, c + a, r + b, gdp])
used = {(w[1], w[2]) for w in works}
for n, lon, lat, pop, pre, _ in COUNTIES:
    c, r = grid(lon, lat); c, r = land_near(int(c - .5 * (int(r) & 1)), int(r))
    while (c, r) in used: c += 1
    used.add((c, r)); patch(c, r, 3 if n.endswith('市区') else 1); counties.append([n, c, r, pop, pre])
def lines(name, ok):
    out = []
    for f in load(name):
        g = f['geometry']
        if not g or not ok(f['properties']): continue
        for l in ([g['coordinates']] if g['type'] == 'LineString' else g['coordinates']):
            a = np.array(l)[:, :2]
            if a[:, 0].max() < 72 or a[:, 0].min() > 137 or a[:, 1].max() < 17 or a[:, 1].min() > 55: continue
            c, r = grid(np.clip(a[:, 0], 60, 150), np.clip(a[:, 1], 5, 65)); cur = []
            for u, v in zip(c, r):
                if 0 <= u < C and 0 <= v < R and cn[int(v), int(u)]: cur.append([round(float(u), 1), round(float(v), 1)])
                else:
                    if len(cur) > 1: out.append(cur)
                    cur = []
            if len(cur) > 1: out.append(cur)
    return out
plan = {'hq': ['温州', '湖州'], 'fronts': [['衢州', '金华', '绍兴', '宁波'], ['丽水', '温州']]} if AREA == 'zhejiang' else {'hq': ['福州', '南昌'], 'fronts': [['赣州', '龙岩', '三明', '南平', '衢州', '杭州']], 'origin': [X0, Y1], 'inner': inner, 'bridged': ['思明区', '东山县']} if ZHE else {}
TF = os.path.join(HERE, {'zhejiang': 'towns.json', 'three': 'towns_three.json'}.get(AREA, '-'))
TOWNS = json.load(open(TF)) if os.path.exists(TF) else {}   # 真实建成区，第一格是县城中心（town.py 算的）
if TOWNS: plan['towns'] = [[[c[1], c[2]]] + [p for p in TOWNS[c[0]] if p != [c[1], c[2]]] for c in counties]
extra = json.dumps({**plan, 'counties': counties, 'works': works, 'cities': cities, 'rivers': lines('ne_10m_rivers_lake_centerlines', lambda p: (p.get('scalerank') or 9) <= 6), 'rails': lines('ne_10m_railroads', lambda p: True)}, ensure_ascii=False, separators=(',', ':')).encode()
with gzip.open(OUT, 'wb', compresslevel=6) as f:
    f.write(struct.pack('<II', C, R)); f.write(H.tobytes()); f.write(ground.tobytes()); f.write(extra)
print('文件 MB', os.path.getsize(OUT) / 1e6, '陆地格', int(cn.sum()), '封顶格', int((H == 254).sum()))
ok = cn[:, 1:] & cn[:, :-1]; print('相邻格落差超过 100 米', round(100 * float((np.abs(H[:, 1:].astype(int) - H[:, :-1]) > 10)[ok].mean()), 1), '%')
if PREVIEW != '-':
    k = 1 if ZHE else 8; h = H[::k, ::k].astype(float); g = ground[::k, ::k]
    a = np.stack([np.interp(h, [0, 20, 50, 100, 200, 254], v) for v in ([120, 150, 175, 165, 140, 225], [150, 165, 165, 140, 115, 225], [95, 105, 115, 100, 90, 230])], -1)
    a[g == WATER] = (60, 85, 115); a[g == OUTSIDE] = (45, 48, 45); a[g == CITY] = (230, 60, 50)
    Image.fromarray(a.astype(np.uint8)).save(PREVIEW)
