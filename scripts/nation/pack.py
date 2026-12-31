"""全国地图（500 米一格）→ rust/data/china.map（gzip，不进 git）
用法：python3 -I pack.py <china|zhejiang> <瓦片目录：terrarium x_y.png，全国用 8 级、浙江用 10 级> <Natural Earth geojson 目录> <输出文件> <预览图，不要写 -> [numpy、PIL 所在目录]
文件内容（gzip 之后）：列 u32、行 u32、每格海拔（10 米一档，2540 米以上封顶）、每格地面、
  再跟一段 JSON：城市 [名字, 列, 行]、大河和铁路折线（格子坐标）。
数据：AWS Terrain Tiles（高程）、Natural Earth（海岸、国界、河流、今天的铁路，公有领域）。投影：Albers 等积。"""
import sys, os, json, math, gzip, struct
for p in sys.argv[6:]:
    sys.path.append(p)
import numpy as np
from PIL import Image, ImageDraw
Image.MAX_IMAGE_PIXELS = None
AREA, TILES, NE, OUT, PREVIEW = sys.argv[1:6]
ZHE = AREA == 'zhejiang'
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
CN = [f for f in load('ne_10m_admin_1_states_provinces') if f['properties'].get('iso_3166_2') == 'CN-ZJ'] if ZHE else [f for f in load('ne_10m_admin_0_countries') if f['properties'].get('ADM0_A3') in ('CHN', 'TWN', 'HKG', 'MAC')]
assert CN, '没找到边界'
# 北纬 18 度以南的小岛不要，不然外框要多出一大截
def keep(po): return max(a[1] for a in po[0]) > 18.1
pts = np.concatenate([np.array(po[0])[:, :2] for f in CN for po in rings(f['geometry']) if keep(po)])
x, y = fwd(pts[:, 0], pts[:, 1])
X0, X1, Y0, Y1 = x.min() - 5, x.max() + 5, y.min() - 5, y.max() + 5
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
CITIES = [('北平', 116.40, 39.91), ('天津', 117.20, 39.13), ('沈阳', 123.43, 41.80), ('长春', 125.32, 43.88), ('哈尔滨', 126.63, 45.76), ('锦州', 121.13, 41.10), ('承德', 117.94, 40.97),
  ('张家口', 114.88, 40.82), ('归绥', 111.67, 40.82), ('太原', 112.55, 37.87), ('石家庄', 114.50, 38.04), ('济南', 117.00, 36.67), ('青岛', 120.33, 36.07), ('徐州', 117.20, 34.27), ('郑州', 113.65, 34.76),
  ('开封', 114.35, 34.80), ('洛阳', 112.45, 34.68), ('西安', 108.95, 34.27), ('延安', 109.49, 36.60), ('兰州', 103.83, 36.06), ('银川', 106.27, 38.47), ('西宁', 101.78, 36.62), ('迪化', 87.62, 43.82),
  ('南京', 118.78, 32.05), ('上海', 121.47, 31.23), ('杭州', 120.16, 30.25), ('合肥', 117.28, 31.86), ('蚌埠', 117.36, 32.94), ('武汉', 114.30, 30.60), ('宜昌', 111.29, 30.70), ('襄阳', 112.14, 32.04), ('长沙', 112.97, 28.20),
  ('南昌', 115.89, 28.68), ('福州', 119.30, 26.08), ('厦门', 118.10, 24.46), ('广州', 113.27, 23.13), ('桂林', 110.28, 25.28), ('南宁', 108.37, 22.82), ('海口', 110.33, 20.02), ('台北', 121.52, 25.04),
  ('重庆', 106.55, 29.56), ('成都', 104.07, 30.66), ('贵阳', 106.71, 26.58), ('昆明', 102.71, 25.04), ('拉萨', 91.13, 29.65), ('温州', 120.65, 28.01), ('孟良崮', 118.196, 35.577), ('宝鸡', 107.14, 34.37), ('汉口北', 114.2, 31.2)]
CITIES.pop()
if ZHE:
    CITIES = [('杭州', 120.16, 30.25), ('嘉兴', 120.75, 30.75), ('湖州', 120.09, 30.89), ('绍兴', 120.58, 30.00), ('宁波', 121.55, 29.87), ('舟山', 122.11, 30.02), ('金华', 119.65, 29.08), ('衢州', 118.87, 28.94),
      ('台州', 121.12, 28.85), ('丽水', 119.92, 28.45), ('温州', 120.65, 28.01), ('建德', 119.28, 29.47), ('诸暨', 120.24, 29.71), ('义乌', 120.07, 29.31), ('嵊州', 120.82, 29.59), ('宁海', 121.43, 29.29), ('瑞安', 120.65, 27.78), ('龙泉', 119.14, 28.07), ('永嘉', 120.69, 28.15), ('青田', 120.29, 28.14)]
cities = []
for n, lon, lat in CITIES:
    c, r = grid(lon, lat); c, r = int(c - .5 * (int(r) & 1)), int(r); cities.append([n, c, r])
    if n != '孟良崮':
        for dr in range(-3, 4):
            for dc in range(-3, 4):
                if dr * dr + dc * dc <= 9 and ground[r + dr, c + dc] == 0: ground[r + dr, c + dc] = CITY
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
plan = {'hq': ['温州', '湖州'], 'fronts': [['建德', '诸暨', '绍兴', '宁波'], ['衢州', '金华', '丽水', '温州']]} if ZHE else {}
extra = json.dumps({**plan, 'cities': cities, 'rivers': lines('ne_10m_rivers_lake_centerlines', lambda p: (p.get('scalerank') or 9) <= 6), 'rails': lines('ne_10m_railroads', lambda p: True)}, ensure_ascii=False, separators=(',', ':')).encode()
with gzip.open(OUT, 'wb', compresslevel=6) as f:
    f.write(struct.pack('<II', C, R)); f.write(H.tobytes()); f.write(ground.tobytes()); f.write(extra)
print('文件 MB', os.path.getsize(OUT) / 1e6, '陆地格', int(cn.sum()), '封顶格', int((H == 254).sum()))
ok = cn[:, 1:] & cn[:, :-1]; print('相邻格落差超过 100 米', round(100 * float((np.abs(H[:, 1:].astype(int) - H[:, :-1]) > 10)[ok].mean()), 1), '%')
if PREVIEW != '-':
    k = 1 if ZHE else 8; h = H[::k, ::k].astype(float); g = ground[::k, ::k]
    a = np.stack([np.interp(h, [0, 20, 50, 100, 200, 254], v) for v in ([120, 150, 175, 165, 140, 225], [150, 165, 165, 140, 115, 225], [95, 105, 115, 100, 90, 230])], -1)
    a[g == WATER] = (60, 85, 115); a[g == OUTSIDE] = (45, 48, 45); a[g == CITY] = (230, 60, 50)
    Image.fromarray(a.astype(np.uint8)).save(PREVIEW)
