# 第二、三次温州战役的地图（城西：藤桥、瞿溪到永强）：列从西往东，行从北往南
import sys,re,math,numpy as np
D=sys.argv[1]; CAMP=sys.argv[2]
src=open(D+'/scripts/north1944.py').read(); src=src[:src.index("S=12.0; dx=")]
src=src.replace("osm/water.json","osm/water2.json").replace("f'{D}/wz.npz'","f'{D}/wz_west.npz'")
src=re.sub(r"COLS,ROWS=86,90; LON0,LAT0=120\.495,27\.692","COLS,ROWS=84,62; LON0,LATN=120.445,28.145",src)
i=src.index("def ll("); j=src.index("G=np.zeros((ROWS,COLS))")
src=src[:i]+'''def ll(c,r): return LON0+(c+.5+(.5 if r%2 else 0))*KM/kx, LATN-(r+.5)*KM*.8660254/ky
def cell(lon,lat):
    r=round((LATN-lat)*ky/KM/.8660254-.5); return round((lon-LON0)*kx/KM-.5-(.5 if r%2 else 0)),r
'''+src[j:]
exec(src)
g=np.zeros((ROWS,COLS),int); g[water]=1
for r in range(ROWS):
    for c in range(COLS):
        if not water[r,c]:
            if inside(ll(c,r),CITY): g[r,c]=2
for c,r in [(22,2)]: g[r,c]=1; water[r,c]=True   # 旧图上江面连续，格子化时断开的一格补上
h=np.where(water,0,np.clip(np.round(G/10),0,250)).astype(int)
city=[(c,r) for r in range(ROWS) for c in range(COLS) if g[r,c]==2]
mc=np.mean([c for c,_ in city]); mr=np.mean([r for _,r in city]); ctr=min(city,key=lambda p:(p[0]-mc)**2+(p[1]-mr)**2)
print('城中心',ctr,'城格',len(city))
open(D+'/west_raw.bin','wb').write(bytes(h.astype('uint8').ravel())+bytes(g.astype('uint8').ravel()))
P={'藤桥':(120.501,28.068),'泽雅':(120.482,28.033),'瞿溪':(120.53,27.989),'郭溪':(120.57,27.995),'仰义':(120.587,28.059),'渚浦岭':(120.608,28.002),'景山':(120.62,28.001),'潘桥':(120.571,27.953),'白象':(120.68,27.931),'状元桥':(120.76,27.974),'寺前街':(120.823,27.927),'宁村所城':(120.845,27.924),'上戍':(120.53,28.085),'新桥':(120.62,27.985),'天长岭':(120.535,28.03)}
reach={ctr}; q=deque([ctr])
while q:
    p=q.popleft()
    for n in nb(*p):
        if n not in reach and g[n[1],n[0]]!=1 and abs(h[n[1],n[0]]-h[p[1],p[0]])<=10: reach.add(n); q.append(n)
for k,v in P.items():
    c,r=cell(*v); print(k,(c,r),'地面',g[r,c],'高',h[r,c]*10,'通' if (c,r) in reach else '不通')
for r in range(ROWS): print('%2d '%r+(' ' if r%2 else '')+' '.join('~' if g[r,c]==1 else '#' if g[r,c]==2 else ('.' if h[r,c]<=2 else '-' if h[r,c]<=10 else '+' if h[r,c]<=25 else '^') for c in range(COLS)))
