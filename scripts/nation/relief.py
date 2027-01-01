"""3D 地图用的细地形 → rust/data/zhejiang.relief，并把 zhejiang.map 的海岸、大湖对齐到卫星数据。之后要再跑一遍 border.py。
用法：python3 -I relief.py <numpy、PIL 目录> <terrarium 10 级瓦片目录 x_y.png> <WorldCover wc.npy> <DataV 边界目录> <Natural Earth 目录> <zhejiang.map> <zhejiang.relief> <预览图>
relief（gzip 之后）：宽 u32、高 u32、每格战场几个像素 u32、海拔 i16（米，按行做差）、地表 u8（ESA WorldCover 的类别号 ÷ 10，海和湖是 8）；border.py 再接上每像素的县号 + 1。
数据：AWS Terrain Tiles（高程）；ESA WorldCover 2021 v200（CC BY 4.0，© ESA WorldCover project / 含 Copernicus Sentinel 数据）；阿里 DataV 省界。"""
import sys; sys.path.append(sys.argv[1])
import numpy as np, math, json, gzip, struct, os
from PIL import Image, ImageDraw
TILES, WC, DL, NE, MAP, OUT, PREVIEW = sys.argv[2:9]
K = 3                                   # 一格 500 米切成 3 份
P1, P2, P0, L0 = [math.radians(v) for v in (25, 47, 35, 105)]
NN = (math.sin(P1) + math.sin(P2)) / 2; CC = math.cos(P1) ** 2 + 2 * NN * math.sin(P1); RE = 6371.; R0 = RE * math.sqrt(CC - 2 * NN * math.sin(P0)) / NN
def fwd(lon, lat):
    lon, lat = np.radians(lon), np.radians(lat); r = RE * np.sqrt(CC - 2 * NN * np.sin(lat)) / NN; t = NN * (lon - L0); return r * np.sin(t), R0 - r * np.cos(t)
def inv(X, Y):
    q = np.hypot(X, R0 - Y); return np.degrees(L0 + np.arctan2(X, R0 - Y) / NN), np.degrees(np.arcsin(np.clip((CC - (q * NN / RE) ** 2) / (2 * NN), -1, 1)))
DX, DY = .5, .5 * math.sqrt(3) / 2
def rings(g): return [g['coordinates']] if g['type'] == 'Polygon' else g['coordinates']
f = [f for f in json.load(open(NE + '/ne_10m_admin_1_states_provinces.json'))['features'] if f['properties'].get('iso_3166_2') == 'CN-ZJ'][0]
p = np.concatenate([np.array(q[0])[:, :2] for q in rings(f['geometry']) if max(a[1] for a in q[0]) > 18.1]); x, y = fwd(p[:, 0], p[:, 1]); X0, Y1 = x.min() - 5, y.max() + 5
b = gzip.open(MAP).read(); C, R = struct.unpack('<II', b[:8]); n = C * R
H = np.frombuffer(b, np.uint8, n, 8).reshape(R, C).copy(); ground = np.frombuffer(b, np.uint8, n, 8 + n).reshape(R, C).copy(); ex = json.loads(b[8 + 2 * n:])
X0, Y1 = ex.get('origin', (X0, Y1))      # 三省图的左上角写在图里
TOP = 4000 if 'origin' in ex else 1950
# 高程瓦片拼成一张
fs = [tuple(map(int, f[:-4].split('_'))) for f in os.listdir(TILES) if f.endswith('.png')]
x0, y0 = min(f[0] for f in fs), min(f[1] for f in fs); x1, y1 = max(f[0] for f in fs), max(f[1] for f in fs)
M = np.zeros(((y1 - y0 + 1) * 256, (x1 - x0 + 1) * 256), np.float32)
for a, c in fs:
    t = np.asarray(Image.open(f'{TILES}/{a}_{c}.png').convert('RGB')).astype(np.float32); M[(c - y0) * 256:(c - y0 + 1) * 256, (a - x0) * 256:(a - x0 + 1) * 256] = t[..., 0] * 256 + t[..., 1] + t[..., 2] / 256 - 32768
wc = np.load(WC, mmap_mode='r'); N = 1024
W, T = C * K, int(round(R * math.sqrt(3) / 2 * K)); z = np.zeros((T, W), np.int16); cov = np.zeros((T, W), np.uint8)
for s in range(0, T, 256):              # 像素是正方形的：边长 = 500 米 / K
    rr = np.arange(s, min(T, s + 256)); X, Y = np.meshgrid(X0 + (np.arange(W) + .5) * DX / K, Y1 - (rr + .5) * DX / K); lon, lat = inv(X, Y)
    px = ((lon + 180) / 360 * N - x0) * 256 - .5; la = np.radians(lat); py = ((1 - np.arcsinh(np.tan(la)) / math.pi) / 2 * N - y0) * 256 - .5
    px = np.clip(px, 0, M.shape[1] - 2); py = np.clip(py, 0, M.shape[0] - 2); i, j = px.astype(int), py.astype(int); u, v = px - i, py - j
    z[rr] = np.round((M[j, i] * (1 - u) + M[j, i + 1] * u) * (1 - v) + (M[j + 1, i] * (1 - u) + M[j + 1, i + 1] * u) * v)
    ci = np.floor((lon - 123) * 1500 + wc.shape[1]).astype(int); ri = np.floor((33 - lat) * 1500).astype(int); ok = (ci >= 0) & (ci < wc.shape[1]) & (ri >= 0) & (ri < wc.shape[0])
    cov[rr] = np.where(ok, wc[np.clip(ri, 0, wc.shape[0] - 1), np.clip(ci, 0, wc.shape[1] - 1)] // 10, 0)
del M
# 瓦片里的坏点：比周围 7×7 的中位数高出或低下 250 米以上的，换成中位数
Z = z.copy(); bad = 0
for s in range(0, T, 128):
    a = np.pad(Z, 3, mode='edge')[s:s + 134]; h = a.shape[0] - 6
    if h <= 0: break
    st = np.stack([a[dy:dy + h, dx:dx + W] for dy in range(0, 7, 2) for dx in range(0, 7, 2)]); md = np.median(st, 0)
    q = (np.abs(Z[s:s + h] - md) > 250) | (Z[s:s + h] > TOP) | (Z[s:s + h] < -15); z[s:s + h][q] = np.clip(md[q], 0, TOP - 21); bad += int(q.sum())
print('坏点', bad)
nodata = cov == 0; cov[nodata & (z <= 2)] = 8; cov[nodata & (z > 2)] = 1; cov[cov == 9] = 3
# 战场：一格里过半是水算水
def near(k): r = np.arange(R); return np.clip(((r + .5) * math.sqrt(3) / 2 * K + k).astype(int), 0, T - 1)
wet = np.zeros((R, C)); hh = np.zeros((R, C))
for dy in (-1, 0, 1):
    for dx in range(K):
        cc = np.clip(((np.arange(C)[None, :] + .5 * (np.arange(R) & 1)[:, None]) * K + dx).astype(int), 0, W - 1); g = near(dy)[:, None]
        wet += cov[g, cc] == 8; hh += np.maximum(z[g, cc], 0)
wet /= 3 * K; hh /= 3 * K
def nb(c, r): o = r & 1; return ((c + 1, r), (c - 1, r), (c - 1 + o, r - 1), (c + o, r - 1), (c - 1 + o, r + 1), (c + o, r + 1))
w = wet > .5; town = np.zeros((R, C), bool)
for t in ex['towns']:
    for c, r in t: town[r, c] = True
for q in ex['works'] + ex['cities']: town[q[2], q[1]] = True
w &= ~town; seen = np.zeros((R, C), bool); big = np.zeros((R, C), bool); lakes = []
for r0, c0 in zip(*np.nonzero(w)):
    if seen[r0, c0]: continue
    seen[r0, c0] = True; Q = [(c0, r0)]
    for c, r in Q:
        for c2, r2 in nb(c, r):
            if 0 <= c2 < C and 0 <= r2 < R and w[r2, c2] and not seen[r2, c2]: seen[r2, c2] = True; Q.append((c2, r2))
    if len(Q) >= 60:                    # 不到 15 平方公里的塘和河段不挡路
        lakes.append(len(Q)); big[[q[1] for q in Q], [q[0] for q in Q]] = True
# 省内是谁的地：DataV 省界（GCJ-02 的 500 米偏差在这里无所谓，县界由 border.py 仔细算）
ims = Image.new('L', (C * 2, R), 0); d = ImageDraw.Draw(ims)
for fn in os.listdir(DL):
    if fn[:6].isdigit() and not fn.startswith('0000', 2):
        for f in json.load(open(f'{DL}/{fn}'))['features']:
            for po in rings(f['geometry']):
                a = np.array(po[0])[:, :2]; x, y = fwd(a[:, 0] - .0045, a[:, 1] + .0025); d.polygon(list(zip(((x - X0) / DX * 2 - 1).tolist(), ((Y1 - y) / DY - .5).tolist())), fill=1)
P = np.asarray(ims); inside = np.stack([P[r, (r & 1):][:: 2][:C] if r & 1 else P[r, ::2] for r in range(R)]) > 0 if False else P[np.arange(R)[:, None], np.clip(np.arange(C)[None, :] * 2 + (np.arange(R) & 1)[:, None], 0, 2 * C - 1)] > 0
old = ground.copy(); ground[:] = np.where(big, 1, np.where(inside | town, 0, 8)); ground[(old == 2) & (ground == 0)] = 2
# 现实里有海堤连着陆地的岛：从岛上找最短的一条水路填成陆地
def spread(src, ok):
    came = {p: None for p in src}; Q = list(src)
    for p in Q:
        yield p, came
        for q in nb(*p):
            if 0 <= q[0] < C and 0 <= q[1] < R and q not in came and ok(*q): came[q] = p; Q.append(q)
for name in ex.get('bridged', []):
    at = next(tuple(t[1:3]) for t in ex['counties'] if t[0] == name); isle = {p for p, _ in spread([at], lambda c, r: ground[r, c] in (0, 2))}; print(name, '岛', len(isle), '格', end=' ')
    for p, came in spread(sorted(isle), lambda c, r: ground[r, c] != 8):
        if p not in isle and ground[p[1], p[0]] != 1 and sum(1 for _ in zip(range(3000), spread([p], lambda c, r: ground[r, c] in (0, 2)))) == 3000: break
    else: raise SystemExit('没有连上')
    dam = 0
    while p not in isle:
        if ground[p[1], p[0]] == 1: ground[p[1], p[0]] = 0; dam += 1; cov[int((p[1] + .5) * math.sqrt(3) / 2 * K) - 1:int((p[1] + .5) * math.sqrt(3) / 2 * K) + 2, int((p[0] + .5 * (p[1] & 1)) * K):int((p[0] + .5 * (p[1] & 1)) * K) + K] = 5
        p = came[p]
    print('海堤', dam, '格')
H[(old == 1) & (ground != 1)] = np.clip(np.round(hh / 10), 0, 254)[(old == 1) & (ground != 1)]; H[ground == 1] = np.where(hh > 15, np.clip(np.round(hh / 10), 0, 254), 0)[ground == 1]; H[ground == 8] = np.clip(np.round(hh / 10), 0, 254)[ground == 8]
print('水面块', sorted(lakes)[::-1][:8], '海变陆', int(((old == 1) & (ground == 0)).sum()), '陆变水', int((np.isin(old, (0, 2)) & (ground == 1)).sum()), '界外变', int(((old == 8) != (ground == 8)).sum()), '省内陆地', int(np.isin(old, (0, 2)).sum()), '→', int(np.isin(ground, (0, 2)).sum()))
with gzip.open(MAP, 'wb', compresslevel=6) as f: f.write(b[:8]); f.write(H.tobytes()); f.write(ground.tobytes()); f.write(b[8 + 2 * n:])
# 湖面压平，海面归零
z[cov == 8] = np.where(z[cov == 8] > 12, z[cov == 8], 0)
dz = np.diff(z, axis=1, prepend=np.int16(0)).astype('<i2').view(np.uint8).reshape(T, W, 2)
with gzip.open(OUT, 'wb', compresslevel=9) as f: f.write(struct.pack('<III', W, T, K)); f.write(dz[..., 0].tobytes()); f.write(dz[..., 1].tobytes()); f.write(cov.tobytes())
print('细图', W, T, '文件 MB', os.path.getsize(OUT) / 1e6, '最高', int(z.max()), '地表', dict(zip(*[v.tolist() for v in np.unique(cov, return_counts=True)])))
pal = np.zeros((16, 3)); pal[[1, 2, 3, 4, 5, 6, 8]] = [(62, 96, 58), (120, 130, 80), (130, 145, 85), (165, 165, 100), (190, 175, 165), (160, 140, 110), (50, 85, 115)]
g = np.gradient(z.astype(np.float32)); li = np.clip(1 + (g[1] + g[0]) / 90, .4, 1.5)[..., None]; im = np.clip(pal[cov] * np.where(cov[..., None] == 8, 1, li), 0, 255).astype(np.uint8)
Image.fromarray(im[::2, ::2]).save(PREVIEW)
