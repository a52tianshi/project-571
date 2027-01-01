"""把 rust/data/regions 里已经生成的地区编成目录 index.json，窗口照着它列出能勾选的地区。用法：python3 -I index.py <regions 目录>"""
import gzip, json, struct, sys
from pathlib import Path
D = Path(sys.argv[1])
GROUPS = [('华东', '310000 320000 330000 340000 350000 360000 370000'), ('华中', '410000 420000 430000'), ('华南', '440000 450000 460000 810000 820000'),
          ('华北', '110000 120000 130000 140000 150000'), ('东北', '210000 220000 230000'), ('西南', '500000 510000 520000 530000 540000'),
          ('西北', '610000 620000 630000 640000 650000'), ('可选', 'TWN KOR PRK MNG')]
out = []
for group, ids in GROUPS:
    for i in ids.split():
        if not all((D / f'{i}.{s}').is_file() for s in ('map', 'relief')):
            print('还没生成', i); continue
        b = gzip.open(D / f'{i}.map').read(); w, h = struct.unpack('<2i', b[12:20]); e = json.loads(b[20 + 4 * w * h:])
        name = e['name']
        for x in ('特别行政区', '维吾尔自治区', '回族自治区', '壮族自治区', '自治区', '省', '市'):
            name = name.removesuffix(x)
        out.append(dict(id=i, name={'蒙古国': '外蒙古'}.get(name, name), counties=len(e['counties']), group=group))
(D / 'index.json').write_text(json.dumps(out, ensure_ascii=False, indent=0))
print(len(out), '块', sum(x['counties'] for x in out), '个县；大陆和港澳', sum(x['counties'] for x in out if x['group'] != '可选'))
