"""按全局格网生成省级地图。用法：NUMPY=<numpy、PIL、scipy 所在目录> python3 -I region.py --raw <原始数据目录> --ne <Natural Earth 目录> 330000 360000 350000
全量：把编号换成 --all；已有的一对文件跳过，--force 可重做。
原始数据目录里：t10/x_y.png（terrarium 10 级）、wc/N27E114.npy（WorldCover 缩略层）、cn.json、prov/、bounds/（DataV 县界）、abroad/（geoBoundaries）、wl（该有哪些 WorldCover 瓦片）。
districts.json 说明哪些市辖区合成一个“某某市区”，逐区的判断和理由在 districts.tsv。
地图编号用 DataV 省级 adcode，可选四块用 TWN、MNG、KOR、PRK。
数据与投影同 pack.py、relief.py、border.py。全程只读本地原始数据。
"""
import argparse
import collections
import functools
import gzip
import json
import math
import os
from pathlib import Path
import resource
import struct
import sys
import tempfile
import time

if os.environ.get('NUMPY'):
    sys.path.append(os.environ['NUMPY'])
import numpy as np
from PIL import Image, ImageDraw
from scipy import ndimage, sparse

Image.MAX_IMAGE_PIXELS = None
HERE = Path(__file__).resolve().parent
DATA = HERE.parents[1] / 'rust/data'
ABROAD = {'TWN': '台湾省', 'MNG': '蒙古国', 'KOR': '韩国', 'PRK': '朝鲜'}
ALIASES = {'zhejiang': '330000', 'jiangxi': '360000', 'fujian': '350000', '710000': 'TWN'}
DX, DY = .5, .5 * math.sqrt(3) / 2
PIX = DX / 3
HALO = 61
GAP = 3
P1, P2, P0, L0 = map(math.radians, (25, 47, 35, 105))
NN = (math.sin(P1) + math.sin(P2)) / 2
CC = math.cos(P1)**2 + 2 * NN * math.sin(P1)
RE = 6371.
R0 = RE * math.sqrt(CC - 2 * NN * math.sin(P0)) / NN


class Missing(Exception):
    """输入尚未齐全，可以跳过本地区。"""


def features(path):
    with path.open() as f:
        return json.load(f)['features']


def rings(g):
    return [g['coordinates']] if g['type'] == 'Polygon' else g['coordinates']


def fwd(lon, lat):
    lon, lat = np.radians(lon), np.radians(lat)
    r = RE * np.sqrt(CC - 2 * NN * np.sin(lat)) / NN
    t = NN * (lon - L0)
    return r * np.sin(t), R0 - r * np.cos(t)


def inv(x, y):
    q = np.hypot(x, R0 - y)
    return (np.degrees(L0 + np.arctan2(x, R0 - y) / NN),
            np.degrees(np.arcsin(np.clip((CC - (q * NN / RE)**2) / (2 * NN), -1, 1))))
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


def polygons(fs, gcj02=False):
    for f in fs:
        for po in rings(f['geometry']):
            # 南海诸岛、东沙离得太远，带上的话这一块要大好几倍，全是海
            top, west = max(a[1] for a in po[0]), min(a[0] for a in po[0])
            if top < 18.1 or top < 21.3 and west > 116:
                continue
            out = []
            for ring in po:
                lon, lat = np.asarray(ring)[:, :2].T
                if gcj02:
                    lon, lat = wgs(lon, lat)
                out.append(np.column_stack(fwd(lon, lat)))
            yield tuple(out)


def bounds(po):
    a = po[0]
    return (*a.min(axis=0), *a.max(axis=0))


def intersects(a, b):
    return a[0] <= b[2] and a[2] >= b[0] and a[1] <= b[3] and a[3] >= b[1]


def raster(items, box, origin, fine=False):
    """先量化到全局坐标再平移，避免块原点和负坐标改变边界取整。"""
    x, y, w, h = box
    step, sy = (PIX, PIX) if fine else (DX, DY)
    x0, y1 = origin
    extent = (x0 + (x - 2) * step, y1 - (y + h + 2) * sy,
              x0 + (x + w + 2) * step, y1 - (y - 2) * sy)
    out = Image.new('I;16', (w, h))
    draw = ImageDraw.Draw(out)
    for po, span, value in items:
        if not intersects(span, extent):
            continue
        # 洞只擦掉当前面的像素，保留其他区划已经画过的像素。
        for odd in range(1 if fine else 2):
            coords = [np.floor(np.column_stack(((p[:, 0] - x0) / step - .5 - odd * .5,
                                                (y1 - p[:, 1]) / sy - .5))).astype('i4')
                      for p in po]
            left, top = np.maximum(coords[0].min(axis=0), (x, y))
            right, bottom = np.minimum(coords[0].max(axis=0) + 1, (x + w, y + h))
            if right <= left or bottom <= top:
                continue
            m = Image.new('L', (int(right - left), int(bottom - top)))
            d = ImageDraw.Draw(m)
            for k, p in enumerate(coords):
                d.polygon(list(map(tuple, (p - (left, top)).tolist())), fill=0 if k else 255)
            if not fine:
                d = ImageDraw.Draw(m)
                for row in range(int((1 - odd - top) % 2), m.height, 2):
                    d.line((0, row, m.width - 1, row), fill=0)
            out.paste(int(value), (int(left - x), int(top - y), int(right - x), int(bottom - y)), m)
    return np.array(out)


class Source:
    def __init__(self, raw, ne):
        self.raw, self.ne = raw, ne
        zj = [f for f in features(ne / 'ne_10m_admin_1_states_provinces.json')
              if f['properties'].get('iso_3166_2') == 'CN-ZJ']
        pts = np.concatenate([p[0] for p in polygons(zj) if len(p[0])])
        # 全局原点定在浙江省界的左上角外 5 公里，最早那张浙江图就是这么放的
        self.origin = (pts[:, 0].min() - 5, pts[:, 1].max() + 5)
        self.provinces = {}
        for f in features(raw / 'cn.json'):
            code = str(f['properties']['adcode'])
            if len(code) == 6 and code.isdigit() and code != '710000':
                self.provinces[code] = f['properties']['name']
        self.provinces.update(ABROAD)
        self.codes = sorted(self.provinces)
        self.shapes = []
        self.missing_shapes = {}
        self.land = [(p, bounds(p), 1) for p in polygons(features(ne / 'ne_10m_land.json'))]
        self.wc_plan = set((raw / 'wl').read_text().split()) if (raw / 'wl').exists() else None
        self.counties, self.cities = [json.loads((HERE / n).read_text())
                                     for n in ('counties.json', 'cities.json')]
        # 哪些市辖区合成一个“某某市区”：六位代码 → 县表里的名字
        self.merge = json.loads((HERE / 'districts.json').read_text())
        for code in self.codes:
            try:
                fs = (features(raw / 'abroad' / f'{code}-ADM1.json') if code in ABROAD
                      else self.prov_children(code))
            except FileNotFoundError as e:
                self.missing_shapes[code] = e.filename
                continue
            idx = self.number(code)
            self.shapes.extend((p, bounds(p), idx) for p in polygons(fs, code not in ABROAD))

    @functools.lru_cache(maxsize=8)
    def prov_children(self, code):
        return features(self.raw / 'prov' / f'{code}.json')

    def table_name(self, code):
        return self.provinces[code].removesuffix('特别行政区')

    def number(self, code):
        return self.codes.index(code) + 1

    def box(self, code):
        if code in self.missing_shapes:
            raise Missing(f'缺省级边界：{self.missing_shapes[code]}')
        spans = np.array([span for _, span, i in self.shapes if i == self.number(code)])
        west, south = spans[:, :2].min(axis=0)
        east, north = spans[:, 2:].max(axis=0)
        x0, y1 = self.origin
        x = math.floor((west - 11 - x0) / DX)
        y = 2 * math.floor((y1 - north - 11) / DY / 2)
        return x, y, math.ceil((east + 11 - x0) / DX) - x, math.ceil((y1 - south + 11) / DY) - y

    def owners(self, box, fine=False):
        # 编号小的省先认领重叠格
        own = raster(list(reversed(self.shapes)), box, self.origin, fine)
        # 小缝用各省边界的距离补齐。正方细图用欧氏距离，粗图用实际行列间距。
        if own.any() and (own == 0).any():
            step = (PIX, PIX) if fine else (DY, DX)
            dist, at = ndimage.distance_transform_edt(own == 0, sampling=step, return_indices=True)
            fill = (own == 0) & (dist <= GAP)
            own[fill] = own[tuple(at[:, fill])]
        return own

    def units(self, code):
        """县表顺序就是输出的县号；同名时先看上级再按中心距离匹配。"""
        if code in ABROAD:
            path = HERE / 'abroad.json'
            config = json.loads(path.read_text()).get(code) if path.exists() else None
            if not config:
                raise Missing(f'{path.name} 缺 {code} 的县表')
            fs = features(self.raw / 'abroad' / f"{code}-{config['level']}.json")
            geom = collections.defaultdict(collections.deque)
            for f in fs:
                geom[f['properties']['shapeName']].append(f)
            if collections.Counter({k: len(v) for k, v in geom.items()}) != collections.Counter(u[0] for u in config['units']):
                raise Missing(f'{code} 可选县表和区划的 shapeName 不一致')
            rows, shapes, at = [], [], {}
            for key, name, pop, parent in config['units']:
                # 重名区划按 GeoJSON 与县表中的出现顺序一一匹配。
                ps = list(polygons([geom[key].popleft()]))
                if not name:        # 算在别的地区里（金门在福建）
                    continue
                if (name, parent) in at:        # 大城市的几个区合成一个市区
                    i = at[name, parent]
                    rows[i - 1][3] = round(rows[i - 1][3] + pop, 1)
                else:
                    i = at[name, parent] = len(rows) + 1
                    x, y = max(ps, key=lambda p: len(p[0]))[0].mean(axis=0)
                    rows.append([name, *map(float, inv(x, y)), pop, parent, ABROAD[code]])
                shapes.extend((p, bounds(p), i) for p in ps)
            return rows, shapes, config['gdp']

        name = self.table_name(code)
        rows = [t for t in self.counties if t[5] == name]
        groups = collections.defaultdict(list)
        for i, t in enumerate(rows, 1):
            groups[t[4]].append(i)
        shapes, used = [], set()
        for f in self.prov_children(code):
            p = f['properties']
            parent = p['name'].removesuffix('市')
            if p.get('level') == 'city' and p.get('childrenNum'):
                fs = features(self.raw / 'bounds' / f"{p['adcode']}.json")
                votes = collections.Counter(t[4] for t in rows for h in fs
                                            if t[0] == h['properties']['name'])
                if parent not in groups and votes:
                    parent = votes.most_common(1)[0][0]
            else:
                fs, parent = [f], name.removesuffix('市')
            for h in fs:
                label = self.merge.get(str(h['properties'].get('adcode')), h['properties']['name'])
                center = h['properties'].get('center') or h['properties'].get('centroid')
                if not center:
                    a = np.asarray(next(iter(rings(h['geometry'])))[0])
                    center = a[:, :2].mean(axis=0)
                def nearest(i):
                    t = rows[i - 1]
                    return (t[1] - center[0])**2 + (t[2] - center[1])**2
                match = [i for i, t in enumerate(rows, 1) if t[0] == label]
                local = groups.get(parent, [])
                options = [i for i in match if i in local] or match
                if not options and label.endswith(('县', '区', '市')):
                    # 县改区等区划更新仍沿用表中的人口。
                    renamed = [i for i in local if rows[i - 1][0][:-1] == label[:-1]]
                    if len(renamed) == 1:
                        options = renamed
                if not options:
                    options = [i for i in local if rows[i - 1][0].endswith('市区')] or local
                if not options:
                    options = range(1, len(rows) + 1)
                idx = min(options, key=nearest)
                if rows[idx - 1][0] != label:
                    print(f'  {label} → {rows[idx - 1][0]}（{parent}）')
                used.add(idx)
                shapes.extend((po, bounds(po), idx) for po in polygons([h], True))
        if len(used) != len(rows):
            print('  县表有条目未匹配边界，中心按县表定位：', [t[0] for i, t in enumerate(rows, 1) if i not in used])
        return rows, shapes, None

    @functools.lru_cache(maxsize=8)
    def cover_tile(self, path):
        a = np.load(path, mmap_mode='r')
        if a.shape != (4500, 4500) or a.dtype != np.uint8:
            raise Missing(f'WorldCover 瓦片格式错误：{path}')
        return a

    @functools.lru_cache(maxsize=160)
    def height_tile(self, path):
        with Image.open(path) as im:
            a = np.array(im.convert('RGB'), dtype=np.float32)
        if a.shape != (256, 256, 3):
            raise Missing(f'Terrarium 瓦片格式错误：{path}')
        return a[..., 0] * 256 + a[..., 1] + a[..., 2] / 256 - 32768

    def cover(self, box, missing):
        lon, lat = self.pixel_coords(box)
        ix = np.floor(lon * 1500).astype('i4')
        iy = np.ceil(lat * 1500).astype('i4') - 1
        tx, ty = ix // 4500, iy // 4500
        cov = np.zeros(ix.shape, 'u1')
        for a, b, sel in tile_masks(tx, ty):
            name = f'N{3*b:02d}E{3*a:03d}'
            path = self.raw / 'wc' / f'{name}.npy'
            if path.is_file():
                try:
                    tile = self.cover_tile(path)
                except (OSError, ValueError, Missing):
                    missing.add(f'{path.relative_to(self.raw)}（未下载完整或无法解码）')
                    continue
                cov[sel] = tile[4499 - iy[sel] % 4500, ix[sel] % 4500] // 10
            elif self.wc_plan is None or name in self.wc_plan:
                missing.add(str(path.relative_to(self.raw)))
        # 下载清单以外的海和邻国外扩区，用 NE 海岸闭合水面判断。
        if (cov == 0).any():
            land = raster(self.land, box, self.origin, True)
            cov[cov == 0] = np.where(land[cov == 0], 1, 8)
        cov[cov == 9] = 3
        return cov

    def pixel_coords(self, box):
        x, y, w, h = box
        x0, y1 = self.origin
        return inv(x0 + (np.arange(x, x + w)[None, :] + .5) * PIX,
                   y1 - (np.arange(y, y + h)[:, None] + .5) * PIX)

    def heights(self, box, needed, missing):
        z = np.zeros(needed.shape, 'i2')
        if not needed.any():
            return z
        lon, lat = self.pixel_coords(box)
        px = (lon[needed] + 180) / 360 * 262144 - .5
        py = (1 - np.arcsinh(np.tan(np.radians(lat[needed]))) / math.pi) * 131072 - .5
        ix, iy = np.floor(px).astype('i4'), np.floor(py).astype('i4')
        u, v = px - ix, py - iy
        result = np.zeros(ix.shape, 'f4')
        for ox, oy, weight in ((0, 0, (1-u)*(1-v)), (1, 0, u*(1-v)),
                               (0, 1, (1-u)*v), (1, 1, u*v)):
            col, row = ix + ox, iy + oy
            for a, b, sel in tile_masks(col // 256, row // 256):
                path = self.raw / 't10' / f'{a}_{b}.png'
                if not path.is_file():
                    missing.add(str(path.relative_to(self.raw)))
                    continue
                try:
                    tile = self.height_tile(path)
                except (OSError, Missing):
                    missing.add(f'{path.relative_to(self.raw)}（未下载完整或无法解码）')
                    continue
                result[sel] += tile[row[sel] % 256, col[sel] % 256] * weight[sel]
        z[needed] = np.rint(result).astype('i2')
        return z


def tile_masks(tx, ty):
    """用条带内瓦片的外框缩小筛选范围，避免逐像素排序。"""
    if tx.ndim == 1:
        key = tx * 2048 + ty
        for k in np.unique(key):
            yield int(k // 2048), int(k % 2048), key == k
        return
    for b in range(int(ty.min()), int(ty.max()) + 1):
        rows = np.flatnonzero((ty.min(axis=1) <= b) & (b <= ty.max(axis=1)))
        if not len(rows):
            continue
        s = slice(rows[0], rows[-1] + 1)
        q = tx[s]
        for a in range(int(q.min()), int(q.max()) + 1):
            r, c = np.nonzero((q == a) & (ty[s] == b))
            if len(r):
                yield a, b, (r + s.start, c)


def padded(box, xpad, ypad):
    x, y, w, h = box
    return x - xpad, y - ypad, w + 2*xpad, h + 2*ypad


def pix_box(box):
    x, y, w, h = box
    top, bottom = [round(r * DY / PIX) for r in (y, y + h)]
    return 3*x, top, 3*w, bottom - top


def covered_cells(src, box, missing):
    """同一粗格总从全局像素格取相同的九个样本。"""
    x, y, w, h = box
    wet = np.empty((h, w), bool)
    built = np.empty((h, w), 'u1')
    for s in range(0, h, 64):
        rr = np.arange(y+s, y+min(s+64, h))
        iy = np.floor((rr + .5) * DY / PIX).astype(int)
        ix = 3 * np.arange(x, x+w)[None, :] + (rr[:, None] & 1)
        top = iy[0] - 1
        cov = src.cover((x*3, top, w*3+1, iy[-1]-top+2), missing)
        a = np.zeros((len(rr), w), 'u1')
        b = np.zeros_like(a)
        for dy in (-1, 0, 1):
            for dx in (0, 1, 2):
                q = cov[(iy + dy - top)[:, None], ix + dx - x*3]
                a += q == 8
                b += q == 5
        wet[s:s+len(rr)] = a >= 5
        built[s:s+len(rr)] = b
    return wet, built


def hex_labels(mask, first_row):
    """先标记四连通段，再把六边格的斜邻接合并。"""
    lab, n = ndimage.label(mask)
    edges = []
    for parity in (0, 1):
        off = (parity - first_row) & 1
        a, b = lab[off:-1:2, :], lab[off+1::2, :]
        a, b = (a[:, 1:], b[:, :-1]) if parity == 0 else (a[:, :-1], b[:, 1:])
        ok = (a != 0) & (b != 0) & (a != b)
        edges.append((a[ok], b[ok]))
    a, b = (np.concatenate(q) for q in zip(*edges))
    graph = sparse.coo_matrix((np.ones(len(a), 'u1'), (a, b)), shape=(n+1, n+1)).tocsr()
    _, ids = sparse.csgraph.connected_components(graph, directed=False)
    return ids[lab]


def neighbors(c, r):
    o = r & 1
    return ((c+1, r), (c-1, r), (c-1+o, r-1), (c+o, r-1), (c-1+o, r+1), (c+o, r+1))


def nearest_cell(mask, c, r, radius=60, used=()):
    h, w = mask.shape
    a, b, d, e = max(0, c-radius), max(0, r-radius), min(w, c+radius+1), min(h, r+radius+1)
    if a >= d or b >= e:
        return None
    yy, xx = np.nonzero(mask[b:e, a:d])
    xx, yy = xx+a, yy+b
    for i in np.argsort((xx-c)**2 + .75*(yy-r)**2, kind='stable'):
        p = int(xx[i]), int(yy[i])
        if p not in used:
            return p
    return None


def towns_and_works(src, code, box, own, ground, h, built, rows, gdp):
    x, y, _, _ = box
    x0, y1 = src.origin
    land = own > 0
    used = set()
    counties, towns, works, cities = [], [], [], []
    def locate(lon, lat, mask, occupied=()):
        u, v = fwd(lon, lat)
        row = math.floor((y1 - v) / DY) - y
        col = math.floor((u - x0) / DX - .5*(row & 1)) - x
        return nearest_cell(mask, col, row, used=occupied)

    def patch(c, r, radius):
        for b in range(max(0, r-radius), min(ground.shape[0], r+radius+1)):
            for a in range(max(0, c-radius), min(ground.shape[1], c+radius+1)):
                if ground[b, a] == 0 and (a-c)**2 + (b-r)**2 <= radius**2:
                    ground[b, a] = 2

    for i, (name, lon, lat, pop, parent, _) in enumerate(rows, 1):
        mask = own == i
        center = locate(lon, lat, mask, used)
        if code in ABROAD and mask.any():
            # 可选县城用县内最大连片建成区，中心落在该片内。
            rr, cc = np.nonzero(mask)
            top, left = rr.min(), cc.min()
            section = np.s_[top:rr.max()+1, left:cc.max()+1]
            labels = hex_labels(mask[section] & (built[section] >= 3), y+top)
            counts = np.bincount(labels.ravel())
            counts[0] = 0
            if counts.max():
                a, b = np.nonzero(labels == counts.argmax())
                j = np.argmin((a-a.mean())**2 + (b-b.mean())**2)
                center = int(b[j]+left), int(a[j]+top)
        if center is None and mask.any():
            rr, cc = np.nonzero(mask)
            center = nearest_cell(mask, int(cc.mean()), int(rr.mean()), used=used)
        if center is None:
            center = locate(lon, lat, land, used)
        if center is None and land.any():
            rr, cc = np.nonzero(land)
            center = nearest_cell(land, int(cc.mean()), int(rr.mean()), radius=max(land.shape), used=used)
        if center is None:
            raise Missing(f'{name} 找不到可放县城的陆地')
        c, r = center
        if own[r, c] != i:
            print(f'  {name} 没有可用的本县中心格，使用 {c},{r} 并划给该县')
            own[r, c] = i
            mask[r, c] = True
        used.add(center)
        counties.append([name, c, r, pop, parent])
        patch(c, r, 3 if name.endswith('市区') else 1)
        for threshold in (5, 4, 3):
            start = nearest_cell(mask & (built >= threshold), c, r, 8)
            seen, queue = set(), []
            if start is not None:
                seen.add(start)
                queue.append(start)
            for a, b in queue:
                for p in neighbors(a, b):
                    u, v = p
                    if (0 <= u < mask.shape[1] and 0 <= v < mask.shape[0]
                            and p not in seen and mask[v, u] and built[v, u] >= threshold):
                        seen.add(p)
                        queue.append(p)
            if len(seen) >= 12:
                break
        towns.append([list(center)] + [list(p) for p in sorted(seen - {center})])

    entries = [list(t[:5]) for t in src.cities if t[5] == src.table_name(code)] if gdp is None else []
    groups = collections.defaultdict(list)
    for i, t in enumerate(counties):
        groups[t[4]].append((t, rows[i]))
    if gdp is not None:
        for parent, group in groups.items():
            if parent in gdp:
                t, raw = max(group, key=lambda q: q[0][3])
                entries.append([parent, *raw[1:3], sum(q[0][3] for q in group), gdp[parent]])
    rate = sum(t[4] for t in entries) / max(1, sum(t[3] for t in entries))
    known = {t[0] for t in entries}
    if gdp is None:
        city_names = tuple(known)
        known.update(parent for parent in groups if any(
            parent.startswith(city) and (parent[len(city):] in ('市', '地区', '盟')
                                         or parent.endswith('自治州')) for city in city_names))
    for t, raw in zip(counties, rows):
        if t[4] not in known:
            value = round(t[3] * rate, 2)
            print(f'  {t[0]}（{t[4]}）没有对应工业，按本地区人均 GDP 给 {value} 亿元')
            entries.append([t[0], *raw[1:3], t[3], value])

    # 工业点用县表里的市名：“延边”写成“延边朝鲜族自治州”，“济源市”写成“济源”，不然县找不到自己的工业
    home = {t[0]: t[4] for t in counties}
    for t in entries:
        if t[0] not in groups:
            t[0] = home.get(t[0]) or next((p for p in sorted(groups) if p.startswith(t[0])), t[0])

    for name, lon, lat, _, value in entries:
        center = locate(lon, lat, land)
        if center is None:
            matches = [t for t in counties if name in (t[0], t[4])]
            if not matches:
                print(f'  {name} 无可用工业中心')
                continue
            center = tuple(max(matches, key=lambda t: t[3])[1:3])
        c, r = center
        cities.append([name, c, r])
        spots = [(abs(int(h[b, a])-int(h[r, c])), a, b)
                 for b in range(max(0, r-16), min(r+17, h.shape[0]))
                 for a in range(max(0, c-14), min(c+15, h.shape[1]))
                 if 100 <= (a-c)**2 + .75*(b-r)**2 <= 196 and land[b, a] and (a, b) not in used]
        if spots:
            _, a, b = min(spots)
        else:
            a, b = nearest_cell(land, c, r, used=used) or center
        used.add((a, b))
        patch(a, b, 1)
        works.append([name, a, b, value])
    return dict(counties=counties, towns=towns, works=works, cities=cities)


def clip_lines(src, name, box, region):
    x, y, w, h = box
    x0, y1 = src.origin
    lines = []
    for f in features(src.ne / f'ne_10m_{name}.json'):
        g = f['geometry']
        if g is None or (name.startswith('rivers') and (f['properties'].get('scalerank') or 9) > 6):
            continue
        for line in ([g['coordinates']] if g['type'] == 'LineString' else g['coordinates']):
            a = np.asarray(line)[:, :2]
            c, r = fwd(*a.T)
            c, r = (c-x0)/DX-x, (y1-r)/DY-y
            if c.max() < 0 or c.min() >= w or r.max() < 0 or r.min() >= h:
                continue
            run = []
            # 加密线段，跨界时切成两段。
            for j in range(len(c)-1):
                n = max(1, math.ceil(max(abs(c[j+1]-c[j]), abs(r[j+1]-r[j]))))
                for t in np.arange(n+1 if j == len(c)-2 else n) / n:
                    v = r[j] + t*(r[j+1]-r[j])
                    u = c[j] + t*(c[j+1]-c[j]) - .5*(math.floor(v) & 1)
                    if 0 <= u < w and 0 <= v < h and region[int(v), int(u)]:
                        p = [min(w-.1, round(float(u), 1)), min(h-.1, round(float(v), 1))]
                        if not run or p != run[-1]:
                            run.append(p)
                    elif run:
                        if len(run) > 1:
                            lines.append(run)
                        run = []
            if len(run) > 1:
                lines.append(run)
    return lines


def county_mask(shapes, box, region, fine=False, origin=None):
    own = raster(shapes, box, origin, fine)
    gap = region & (own == 0)
    if gap.any() and own.any():
        at = ndimage.distance_transform_edt(own == 0, sampling=(PIX, PIX) if fine else (DY, DX),
                                            return_distances=False, return_indices=True)
        own[gap] = own[tuple(at[:, gap])]
    own[~region] = 0
    return own


def dams(src, box, region, big, rows):
    """沿旧图做法，把指定岛县接到至少三千格的主陆地。"""
    x, y, w, h = box
    x0, y1 = src.origin
    paths = []
    names = {'厦门市区', '东山县'}
    if not any(t[0] in names for t in rows):
        return paths
    ids = hex_labels(region & ~big, y)
    sizes = np.bincount(ids.ravel())
    sizes[0] = 0
    for i, t in enumerate(rows, 1):
        if t[0] not in names:
            continue
        a, b = fwd(*t[1:3])
        r = math.floor((y1-b)/DY)-y
        c = math.floor((a-x0)/DX-.5*(r & 1))-x
        p = nearest_cell(region & ~big, c, r)
        if p is None or sizes[ids[p[1], p[0]]] >= 3000:
            print(f'  {t[0]} 海堤无需补格' if p else f'  {t[0]} 找不到岛上起点')
            continue
        lab = ids[p[1], p[0]]
        rr, cc = np.nonzero(ids == lab)
        q = list(zip(cc.tolist(), rr.tolist()))
        came = dict.fromkeys(q)
        before = len(paths)
        for c, r in q:
            if sizes[ids[r, c]] >= 3000:
                p = (c, r)
                while came[p] is not None:
                    a, b = p
                    if big[b, a]:
                        paths.append((a, b, i))
                    p = came[p]
                print(f'  {t[0]} 海堤 {len(paths)-before} 格')
                break
            for a, b in neighbors(c, r):
                if (0 <= a < w and 0 <= b < h and abs(a-p[0]) <= 60 and abs(b-p[1]) <= 60
                        and (a, b) not in came and (region[b, a] or big[b, a])):
                    came[a, b] = (c, r)
                    q.append((a, b))
        else:
            print(f'  {t[0]} 未找到 30 公里以内的海堤路线')
    return paths


def fine_output(src, code, box, shapes, paths, out, missing):
    dx, dy, w, h = pix_box(box)
    idx = src.number(code)
    x, y, cw, ch = box
    hh = np.zeros((ch, cw), 'u1')
    iy = np.floor((np.arange(y, y+ch) + .5)*DY/PIX).astype(int)
    ix = 3*np.arange(cw)[None, :] + (np.arange(y, y+ch)[:, None] & 1)
    # 五路字节流先写临时文件，避免大省的五张全尺寸细图同时驻内存。
    with tempfile.TemporaryDirectory(dir=out.parent) as spool:
        files = [Path(spool) / str(i) for i in range(5)]
        writers = [p.open('wb') for p in files]
        try:
            for s in range(0, h, 432):
                length = min(432, h-s)
                strip = (dx, dy+s, w, length)
                pad = math.ceil(10/PIX) + 5
                ext = padded(strip, pad, pad)
                own_src = src.owners(ext, True)
                own = own_src == idx
                d = ndimage.distance_transform_edt(~own, sampling=PIX) if own.any() else None
                near = (d <= 10) if d is not None else own
                sub = np.s_[pad:pad+length, pad:pad+w]
                retain = near[sub]
                detailed = (dx, dy+s-4, w+1, length+8)
                cov = src.cover(detailed, missing)
                ne_land = raster(src.land, detailed, src.origin, True)
                needed = near[pad-4:pad+length+4, pad:pad+w+1] & ((cov != 8) | (ne_land != 0))
                z = src.heights(detailed, needed, missing)
                original = z.copy()
                # 同 relief.py 的 7×7 稀疏中位数。条带四周各多取样，避免接缝。
                a = np.pad(original, ((0, 0), (3, 3)), mode='edge')
                # 左右外缘只影响距外框三像素，通常已经在 10 公里保留区之外。
                stack = np.stack([a[v:v+length+2, u:u+w+1]
                                  for v in (0, 2, 4, 6) for u in (0, 2, 4, 6)])
                md = np.median(stack, axis=0)
                mid = z[3:3+length+2]
                bad = (np.abs(mid-md) > 250) | (mid < -15)
                mid[bad] = np.maximum(md[bad], 0)
                del stack, md, a, original
                county = county_mask(shapes, ext, own, True, src.origin)[sub].copy()
                for c, r, i in paths:
                    aa = 3*c + ((r+y) & 1)
                    bb = iy[r]-dy-s
                    if -1 <= bb <= length:
                        sl = np.s_[max(0, bb-1):min(length, bb+2), aa:min(w, aa+3)]
                        allowed = own_src[sub][sl]
                        ok = (allowed == 0) | (allowed == idx)
                        cov[4:4+length, :w][sl][ok] = 5
                        county[sl][ok] = i
                        retain[sl][ok] = True
                lo, hi = np.searchsorted(iy, [dy+s, dy+s+length])
                rr = iy[lo:hi] - dy - s + 4
                sums = np.zeros((hi-lo, cw), 'i4')
                for v in (-1, 0, 1):
                    for u in (0, 1, 2):
                        sums += np.maximum(z[(rr+v)[:, None], ix[lo:hi]+u], 0)
                hh[lo:hi] = np.clip(np.rint(sums/90), 0, 254)
                z, cov = z[4:4+length, :w], cov[4:4+length, :w]
                z[(cov == 8) & (z <= 12)] = 0
                z[~retain], cov[~retain] = 0, 0
                delta = np.diff(z, axis=1, prepend=np.int16(0)).astype('<i2').view('u1').reshape(length, w, 2)
                q = county.astype('<u2', copy=False).view('u1').reshape(length, w, 2)
                for f, a in zip(writers, (delta[..., 0], delta[..., 1], cov, q[..., 0], q[..., 1])):
                    f.write(a.tobytes())
        finally:
            for f in writers:
                f.close()
        check_missing(missing)
        with gzip.open(out, 'wb', compresslevel=3) as f:
            f.write(struct.pack('<4siiii', b'RGF1', dx, dy, w, h))
            for p in files:
                with p.open('rb') as g:
                    while chunk := g.read(1024*1024):
                        f.write(chunk)
    return hh


def check_missing(paths):
    if paths:
        raise Missing(f'缺 {len(paths)} 块瓦片：' + ' '.join(sorted(paths)))


def generate(src, code, target):
    box = src.box(code)
    x, y, w, h = box
    idx = src.number(code)
    start = time.monotonic()
    rows, shapes, gdp = src.units(code)
    missing = set()
    pad_x, pad_y = math.ceil(HALO/DX), 2*math.ceil(HALO/DY/2)
    ext = padded(box, pad_x, pad_y)
    wet, built = covered_cells(src, ext, missing)
    check_missing(missing)
    labels = hex_labels(wet, ext[1])
    sizes = np.bincount(labels.ravel())
    sizes[0] = 0
    big = sizes[labels] >= 60
    del labels, wet, sizes
    sub = np.s_[pad_y:pad_y+h, pad_x:pad_x+w]
    owners = src.owners(ext)
    region = owners == idx
    distance = ndimage.distance_transform_edt(~region, sampling=(DY, DX))
    close = distance[sub] <= 10
    del distance
    keep = region[sub].copy()
    big = big[sub].copy()
    built = built[sub].copy()
    paths = dams(src, box, keep, big & close, rows)
    for c, r, i in paths:
        if owners[pad_y+r, pad_x+c] not in (0, idx):
            continue
        keep[r, c], big[r, c] = True, False
    paths = [(c, r, i) for c, r, i in paths if keep[r, c] and not big[r, c]]
    del owners, region
    temp = Path(tempfile.mkdtemp(prefix=f'.{code}-', dir=target))
    try:
        height = fine_output(src, code, box, shapes, paths, temp / 'block.relief', missing)
        ground = np.where(big & close, 1, np.where(keep & ~big, 0, 8)).astype('u1')
        own = county_mask(shapes, box, ground == 0, origin=src.origin)
        for c, r, i in paths:
            own[r, c] = i
        # 极小行政区可能在粗格上没有一个县界样本。
        if not own.any() and (ground == 0).any():
            own[ground == 0] = 1
        meta = towns_and_works(src, code, box, own, ground, height, built, rows, gdp)
        meta['rivers'] = clip_lines(src, 'rivers_lake_centerlines', box, keep)
        meta['rails'] = clip_lines(src, 'railroads', box, keep)
        meta.update(id=code, name=src.provinces[code])
        with gzip.open(temp / 'block.map', 'wb', compresslevel=3) as f:
            f.write(struct.pack('<4siiii', b'RGN1', x, y, w, h))
            for a in (height, ground, own.astype('<u2', copy=False)):
                f.write(a.tobytes())
            f.write(json.dumps(meta, ensure_ascii=False, separators=(',', ':')).encode())
        for suffix in ('relief', 'map'):
            os.replace(temp / f'block.{suffix}', target / f'{code}.{suffix}')
    finally:
        for p in temp.iterdir():
            p.unlink()
        temp.rmdir()
    rss = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    print(f'{code} {src.provinces[code]} 完成 {w}×{h}，{time.monotonic()-start:.2f} 秒，进程峰值 RSS {rss/(2**20 if sys.platform == "darwin" else 1024):.1f} MiB', flush=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('regions', nargs='*')
    ap.add_argument('--all', action='store_true')
    ap.add_argument('--force', action='store_true')
    ap.add_argument('--raw', type=Path, required=True)
    ap.add_argument('--ne', type=Path, required=True)
    ap.add_argument('--out', type=Path, default=DATA / 'regions')
    args = ap.parse_args()
    if bool(args.regions) == args.all:
        ap.error('指定地区编号，或使用 --all')
    src = Source(args.raw, args.ne)
    names = {name: code for code, name in src.provinces.items()}
    codes = src.codes if args.all else [ALIASES.get(s, names.get(s, s)) for s in args.regions]
    for code in codes:
        if code not in src.provinces:
            ap.error(f'未知地区 {code}')
    args.out.mkdir(parents=True, exist_ok=True)
    skipped = []
    for code in dict.fromkeys(codes):
        if not args.force and all((args.out / f'{code}.{s}').is_file() for s in ('map', 'relief')):
            print(f'{code} 已有产物，跳过', flush=True)
            continue
        try:
            generate(src, code, args.out)
        except (Missing, FileNotFoundError, OSError) as e:
            print(f'{code} {src.provinces[code]} 跳过：{e}', file=sys.stderr, flush=True)
            skipped.append(code)
    return bool(skipped)


if __name__ == '__main__':
    sys.exit(main())
