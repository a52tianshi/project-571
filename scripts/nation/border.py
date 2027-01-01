"""各县的真实边界：每格归哪个县 → 写进 zhejiang.map 末尾那段 JSON 的 lands。pack.py 重新生成地图以后要再跑一遍。
用法：python3 -I border.py <numpy、PIL 目录> <DataV 边界目录：330100.json … 331100.json> <Natural Earth 目录> <zhejiang.map> <zhejiang.relief> <预览图>
数据：阿里 DataV.GeoAtlas（https://geo.datav.aliyun.com/areas_v3/bound/330100_full.json 等，今天的行政区划）。
它的坐标是 GCJ-02，先换回 WGS-84。没有单列的市辖区并进“某某市区”。"""
import sys; sys.path.append(sys.argv[1])
import numpy as np, math, json, gzip, struct, os
from PIL import Image, ImageDraw
DL, NE, MAP, FINE, PREVIEW = sys.argv[2:7]
P1, P2, P0, L0 = [math.radians(v) for v in (25, 47, 35, 105)]
NN = (math.sin(P1) + math.sin(P2)) / 2; CC = math.cos(P1) ** 2 + 2 * NN * math.sin(P1); RE = 6371.; R0 = RE * math.sqrt(CC - 2 * NN * math.sin(P0)) / NN
def fwd(lon, lat):
    lon, lat = np.radians(lon), np.radians(lat); r = RE * np.sqrt(CC - 2 * NN * np.sin(lat)) / NN; t = NN * (lon - L0); return r * np.sin(t), R0 - r * np.cos(t)
DX, DY = .5, .5 * math.sqrt(3) / 2
def rings(g): return [g['coordinates']] if g['type'] == 'Polygon' else g['coordinates']
f = [f for f in json.load(open(NE + '/ne_10m_admin_1_states_provinces.json'))['features'] if f['properties'].get('iso_3166_2') == 'CN-ZJ'][0]
p = np.concatenate([np.array(q[0])[:, :2] for q in rings(f['geometry']) if max(a[1] for a in q[0]) > 18.1]); x, y = fwd(p[:, 0], p[:, 1]); X0, Y1 = x.min() - 5, y.max() + 5
def gcj(lon, lat):
    """WGS-84 → GCJ-02 的公开近似公式。"""
    a, e = 6378245.0, 0.00669342162296594323; x, y = lon - 105, lat - 35; s = np.sin; pi = math.pi; w = np.sqrt(np.abs(x))
    k = (20 * s(6 * x * pi) + 20 * s(2 * x * pi)) * 2 / 3
    u = -100 + 2 * x + 3 * y + .2 * y * y + .1 * x * y + .2 * w + k + (20 * s(y * pi) + 40 * s(y / 3 * pi)) * 2 / 3 + (160 * s(y / 12 * pi) + 320 * s(y * pi / 30)) * 2 / 3
    v = 300 + x + 2 * y + .1 * x * x + .1 * x * y + .1 * w + k + (20 * s(x * pi) + 40 * s(x / 3 * pi)) * 2 / 3 + (150 * s(x / 12 * pi) + 300 * s(x / 30 * pi)) * 2 / 3
    r = np.radians(lat); m = 1 - e * s(r) ** 2
    return lon + v * 180 / (a / np.sqrt(m) * np.cos(r) * pi), lat + u * 180 / (a * (1 - e) / (m * np.sqrt(m)) * pi)
def wgs(lon, lat):
    u, v = gcj(lon, lat); return 2 * lon - u, 2 * lat - v
b = gzip.open(MAP).read(); C, R = struct.unpack('<II', b[:8]); n = C * R; ground = np.frombuffer(b, np.uint8, n, 8 + n).reshape(R, C); ex = json.loads(b[8 + 2 * n:])
X0, Y1 = ex.get('origin', (X0, Y1))      # 三省图的左上角写在图里
T = ex['counties']; no = {t[0]: i for i, t in enumerate(T)}; land = ~np.isin(ground, (1, 8))
# 奇数行往右错半格，所以奇偶行各画一张
ims = [Image.new('I', (C, R), 0) for _ in range(2)]; ds = [ImageDraw.Draw(i) for i in ims]; used = set()
fb = gzip.open(FINE).read(); W, H, K = struct.unpack('<III', fb[:12]); cov = np.frombuffer(fb, np.uint8, W * H, 12 + 2 * W * H).reshape(H, W); fine = Image.new('I', (W, H), 0); fd = ImageDraw.Draw(fine)
for fn in sorted(os.listdir(DL)):
    if not fn[:6].isdigit() or fn.startswith('0000', 2): continue
    fs = json.load(open(f'{DL}/{fn}'))['features']; own = [T[no[f['properties']['name']]][4] for f in fs if f['properties']['name'] in no]; own = max(own, key=own.count)   # 这是哪个地级市
    for f in fs:
        name = f['properties']['name']
        if name not in no:
            pre = [t for t in T if t[0].endswith('市区') and no.get(t[0]) is not None and t[4] == own]
            assert len(pre) == 1, name; print(name, '→', pre[0][0]); name = pre[0][0]
        used.add(name)
        for po in rings(f['geometry']):
            a = np.array(po[0])[:, :2]; x, y = fwd(*wgs(a[:, 0], a[:, 1])); c, r = (x - X0) / DX, (Y1 - y) / DY
            for odd in (0, 1): ds[odd].polygon(list(zip((c - .5 - .5 * odd).tolist(), (r - .5).tolist())), fill=no[name] + 1)
            fd.polygon(list(zip((c * K - .5).tolist(), (r * K * math.sqrt(3) / 2 - .5).tolist())), fill=no[name] + 1)
assert used == set(no), set(no) - used
e, o = [np.asarray(i) for i in ims]; z = np.where((np.arange(R) & 1)[:, None] == 1, o, e).astype(int); z[~land] = 0
bare = int((land & (z == 0)).sum())
# 两份数据的海岸线差一点：没人认的陆地跟着旁边走
while True:
    gap = land & (z == 0)
    if not gap.any(): break
    w = z.copy()
    for ax, sh in ((0, 1), (0, -1), (1, 1), (1, -1)):
        q = np.roll(z, sh, ax); hit = gap & (w == 0) & (q > 0); w[hit] = q[hit]
    if (w == z).all():                       # 孤岛：归最近的县城
        for r, c in zip(*np.nonzero(gap)): w[r, c] = 1 + min(range(len(T)), key=lambda i: (T[i][1] - c) ** 2 + .75 * (T[i][2] - r) ** 2)
    z = w
print('陆地', int(land.sum()), '补上的格', bare)
for i, t in enumerate(T):
    if z[t[2], t[1]] != i + 1: print('县城不在自己界内：', t[0], '在', T[z[t[2], t[1]] - 1][0])
    out = [(c, r) for c, r in ex['towns'][i] if z[r, c] != i + 1]
    if len(out) > .3 * len(ex['towns'][i]): print('城区有', len(out), '/', len(ex['towns'][i]), '格在界外：', t[0])
v = z.ravel(); cut = np.flatnonzero(np.diff(v)) + 1; s = np.concatenate([[0], cut]); m = np.diff(np.concatenate([s, [n]]))
ex['lands'] = [int(k) for q in zip(v[s], m) for k in q]   # 县号 + 1（0 = 水面、界外）、连着几格
with gzip.open(MAP, 'wb', compresslevel=6) as f: f.write(b[:8 + 2 * n]); f.write(json.dumps(ex, ensure_ascii=False, separators=(',', ':')).encode())
# 细图：省界内全算（河湖也归县），省界外一圈海边的陆地跟着旁边走
q = np.asarray(fine).astype(np.uint8)
blue = np.cumsum(np.cumsum(np.pad(cov == 8, ((21, 20), (21, 20))).astype(np.int32), 0), 1); SEA = (blue[40:-1, 40:-1] - blue[:-41, 40:-1] - blue[40:-1, :-41] + blue[:-41, :-41])[:H, :W] > 500   # 周围一大片水
for _ in range(6):
    gap = (q == 0) & (cov != 8); w = q.copy()
    for ax, sh in ((0, 1), (0, -1), (1, 1), (1, -1)):
        o2 = np.roll(q, sh, ax); hit = gap & (w == 0) & (o2 > 0) & SEA; w[hit] = o2[hit]
    q = w
with gzip.open(FINE, 'wb', compresslevel=9) as f: f.write(fb[:12 + 3 * W * H]); f.write(q.tobytes())
print('段数', len(s), '文件 KB', os.path.getsize(MAP) // 1000)
rng = np.random.RandomState(3); pal = np.vstack([[60, 85, 115], rng.randint(90, 230, (len(T), 3))]).astype(np.uint8); im = Image.fromarray(pal[z]); d = ImageDraw.Draw(im)
for t in T: d.ellipse([t[1] - 2, t[2] - 2, t[1] + 2, t[2] + 2], fill=(0, 0, 0))
im.save(PREVIEW)
