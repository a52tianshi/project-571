"""核对已有地区块。用法：python3 -I scripts/nation/region_check.py
可追加相邻省对，例如 360000:430000 330000:340000。
"""
import gzip
import json
from pathlib import Path
import struct
import sys

# -I 不把脚本目录放到 sys.path。
sys.path.insert(0, str(Path(__file__).resolve().parent))
import region as rg
import numpy as np


def load(code):
    with gzip.open(rg.DATA / 'regions' / f'{code}.map', 'rb') as f:
        magic, x, y, w, h = struct.unpack('<4siiii', f.read(20))
        assert magic == b'RGN1' and y % 2 == 0 and w > 0 and h > 0
        arrays = [np.frombuffer(f.read(w*h*np.dtype(t).itemsize), t).reshape(h, w)
                  for t in ('u1', 'u1', '<u2')]
        meta = json.load(f)
    assert meta['id'] == code
    _, g, own = arrays
    assert np.array_equal(own > 0, np.isin(g, [0, 2]))
    assert own.max() <= len(meta['counties'])
    assert all(town[0] == county[1:3] for town, county in zip(meta['towns'], meta['counties']))
    with gzip.open(rg.DATA / 'regions' / f'{code}.relief', 'rb') as f:
        magic, dx, dy, pw, ph = struct.unpack('<4siiii', f.read(20))
        assert magic == b'RGF1' and (dx, dy, pw, ph) == rg.pix_box((x, y, w, h))
        n = 0
        while chunk := f.read(1024*1024):
            n += len(chunk)
        assert n == 5*pw*ph
    return (x, y, w, h), arrays, meta


def overlap(a, b):
    x, y = max(a[0], b[0]), max(a[1], b[1])
    w = min(a[0]+a[2], b[0]+b[2])-x
    h = min(a[1]+a[3], b[1]+b[3])-y
    assert w > 0 and h > 0
    return x, y, w, h


def section(outer, inner):
    x, y = inner[0]-outer[0], inner[1]-outer[1]
    return np.s_[y:y+inner[3], x:x+inner[2]]


def compare_three(src, blocks):
    hh, gg, oo, mm = rg.old_map(rg.DATA / 'three.map')
    dc, dr = mm['inner']
    assert dr % 2 == 0 and np.allclose(src.origin,
                                       (mm['origin'][0]+dc*rg.DX, mm['origin'][1]-dr*rg.DY))
    ref_box = (-dc, -dr, hh.shape[1], hh.shape[0])
    hb, gb, ob, mb = src.legacy
    zbox, (h, g, own), meta = blocks['330000']
    assert zbox == (0, 0, hb.shape[1], hb.shape[0])
    assert all(np.array_equal(a, b) for a, b in zip((h, g, own), (hb, gb, ob)))
    assert all(meta[k] == mb[k] for k in ('counties', 'towns', 'works', 'cities'))
    print('浙江旧图全框核对通过，海拔、地面、归属、县表、城区相同。')
    ids = {(t[0], t[4]): j for j, t in enumerate(mm['counties'], 1)}
    for code in ('330000', '360000', '350000'):
        box, (h, g, own), meta = blocks[code]
        common = overlap(box, ref_box)
        sa, sb = section(box, common), section(ref_box, common)
        h, g, own = h[sa], g[sa], own[sa]
        roster = np.asarray([0] + [ids.get((t[0], t[4]), -1) for t in meta['counties']])
        diffs = h != hh[sb], g != gg[sb], roster[own] != oo[sb]
        for label, mask in (('全交集', np.ones(g.shape, bool)), ('本块非界外', g != 8),
                            ('本块陆地', own > 0)):
            n = np.count_nonzero(mask)
            print(code, label, n, '海拔/地面/归属', *(np.count_nonzero(d & mask) for d in diffs))
        b = gg[sb]
        print(code, '地面变化（本块→三省图）',
              {(int(a), int(k)): int(np.count_nonzero((g == a) & (b == k)))
               for a in np.unique(g) for k in np.unique(b) if a != k and ((g == a) & (b == k)).any()})
        print(code, '本块海拔差细分（陆对陆/水对水/其余地面组合）',
              np.count_nonzero(diffs[0] & (own > 0) & (oo[sb] > 0)),
              np.count_nonzero(diffs[0] & (g == 1) & (b == 1)),
              np.count_nonzero(diffs[0] & ~((own > 0) & (oo[sb] > 0)) & ~((g == 1) & (b == 1))))


def seam(src, a, b, first, second):
    box = overlap(first[0], second[0])
    oa, ob = [block[1][2][section(block[0], box)] > 0 for block in (first, second)]
    # 独立从两省共同窗口的原始数据算应有陆地，再和两个已写出的县号对照。
    px, py = int(np.ceil(rg.HALO/rg.DX)), 2*int(np.ceil(rg.HALO/rg.DY/2))
    ext = rg.padded(box, px, py)
    s = section(ext, box)
    owner = src.owners(ext)[s]
    missing = set()
    wet, _ = rg.covered_cells(src, ext, missing)
    rg.check_missing(missing)
    ids = rg.hex_labels(wet, ext[1])
    counts = np.bincount(ids.ravel())
    counts[0] = 0
    water = counts[ids[s]] >= 60
    legacy_code = src.number('330000')
    legacy = owner == legacy_code
    expected = np.isin(owner, (src.number(a), src.number(b))) & (~water | legacy)
    gap = np.count_nonzero(expected & ~(oa | ob))
    double = np.count_nonzero(oa & ob)
    print(a, b, '共同窗口', box, '基准陆地', np.count_nonzero(expected),
          '重叠', double, '缝隙', gap)
    return (double, gap)


def main():
    src = rg.Source(rg.SCRATCH / 'all', rg.SCRATCH / 'nation/ne')
    required = ('330000', '360000', '350000')
    blocks = {c: load(c) for c in required}
    compare_three(src, blocks)
    pairs = list(zip(required, required[1:] + required[:1]))
    pairs.extend(tuple(pair.split(':')) for pair in sys.argv[1:])
    failed = False
    for a, b in pairs:
        try:
            for c in (a, b):
                if c not in blocks:
                    blocks[c] = load(c)
            failed |= any(seam(src, a, b, blocks[a], blocks[b]))
        except (FileNotFoundError, rg.Missing) as e:
            print(a, b, '缺数据，未验收', e)
            failed = True
    return failed


if __name__ == '__main__':
    sys.exit(main())
