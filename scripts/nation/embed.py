"""把浙江图原样贴进三省图：海拔、地面、县城、城区、工业点、县界一格不差。放在 border.py 之后跑，跑完自己逐格核对。
用法：python3 -I embed.py <numpy 目录> <zhejiang.map> <three.map>"""
import sys; sys.path.append(sys.argv[1])
import numpy as np, json, gzip, struct, os
def read(p):
    b = gzip.open(p).read(); C, R = struct.unpack('<II', b[:8]); n = C * R; ex = json.loads(b[8 + 2 * n:])
    v = np.array(ex['lands']); own = np.repeat(v[::2], v[1::2]).reshape(R, C)
    return C, R, np.frombuffer(b, np.uint8, n, 8).reshape(R, C).copy(), np.frombuffer(b, np.uint8, n, 8 + n).reshape(R, C).copy(), own, ex
c, r, h, g, own, a = read(sys.argv[2]); C, R, H, G, OWN, b = read(sys.argv[3])
x, y = b['inner']; box = np.s_[y:y + r, x:x + c]; N = len(a['counties']); assert y % 2 == 0 and [t[0] for t in a['counties']] == [t[0] for t in b['counties'][:N]]
mine = g != 8                            # 浙江图上除了界外都照抄
print('不一样的格：地面', int((G[box] != g)[mine].sum()), '海拔', int((H[box] != h)[mine].sum()), '归属', int((OWN[box] != own)[mine].sum()), '/', int(mine.sum()))
for big, small in ((H, h), (G, g), (OWN, own)): big[box] = np.where(mine, small, big[box])
stray = (OWN > 0) & (OWN <= N); stray[box] &= ~mine; print('浙江界外却划给浙江的格', int(stray.sum())); OWN[stray] = 0; G[stray] = 8
move = lambda t: [t[0], t[1] + x, t[2] + y] + t[3:]
b['counties'][:N] = [move(t) for t in a['counties']]; b['towns'][:N] = [[[p[0] + x, p[1] + y] for p in t] for t in a['towns']]
for k in ('works', 'cities'): b[k][:len(a[k])] = [move(t) for t in a[k]]
v = OWN.ravel(); s = np.concatenate([[0], np.flatnonzero(np.diff(v)) + 1]); m = np.diff(np.concatenate([s, [v.size]])); b['lands'] = [int(k) for q in zip(v[s], m) for k in q]
with gzip.open(sys.argv[3], 'wb', compresslevel=6) as f: f.write(struct.pack('<II', C, R)); f.write(H.tobytes()); f.write(G.tobytes()); f.write(json.dumps(b, ensure_ascii=False, separators=(',', ':')).encode())
_, _, H, G, OWN, b = read(sys.argv[3])
assert (H[box] == h)[mine].all() and (G[box] == g)[mine].all() and (OWN[box] == own)[mine].all()
bad = [T[0] for i, T in enumerate(b['counties']) for p in b['towns'][i] if G[p[1], p[0]] in (1, 8) or OWN[p[1], p[0]] != i + 1]; print('城区不在自己陆地上的格', len(bad), sorted(set(bad)))
print('核对通过：浙江一格没变；', len(b['counties']), '个县，文件 MB', os.path.getsize(sys.argv[3]) / 1e6)
