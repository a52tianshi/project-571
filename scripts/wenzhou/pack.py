# 打包成引擎用的数据：海拔（10 米一档）+ 地面（0 陆 1 水 2 温州城 3 瑞安城）
import sys,numpy as np,heapq,json
sys.argv=[sys.argv[0],sys.argv[1]]; D=sys.argv[1]
src=open(D+'/scripts/north1944.py').read(); exec(src[:src.index("S=12.0; dx=")])
g=np.zeros((ROWS,COLS),int); g[water]=1
for r in range(ROWS):
    for c in range(COLS):
        if not water[r,c]:
            if inside(ll(c,r),CITY): g[r,c]=2
            elif inside(ll(c,r),JA): g[r,c]=3
h=np.where(water,0,np.clip(np.round(G/10),0,250)).astype(int)
city=[(c,r) for r in range(ROWS) for c in range(COLS) if g[r,c]==2]
mc=np.mean([c for c,_ in city]); mr=np.mean([r for _,r in city]); ctr=min(city,key=lambda p:(p[0]-mc)**2+(p[1]-mr)**2)
print('城中心',ctr,'城格',len(city))
P={k:cell(*pl(*v)) for k,v in {'瑞安':(580,810),'东山村':(628,881),'莘塍':(722,803),'塘下':(765,630),'白象':(724,308),'白门':(602,362),'老竹':(425,317),'半浦':(445,599),'沙园城':(612,1002),'瞿溪':(271,83),'状元桥':(979,127),'寺前街':(1175,297),'宁村所城':(1240,300),'梅头所城':(998,627),'海安所城':(900,643),'桐溪':(310,452),'仙降':(318,783)}.items()}
P['景山']=cell(120.62,28.001); P['温州城']=ctr
for k,(c,r) in P.items(): print(k,(c,r),'地面',g[r,c],'海拔',h[r,c]*10)
def dist(a):
    d={a:0}; q=[(0,a)]
    while q:
        x,p=heapq.heappop(q)
        if x>d[p]: continue
        for n in nb(*p):
            if g[n[1],n[0]]==1: continue
            u=h[n[1],n[0]]-h[p[1],p[0]]
            if abs(u)>10: continue
            y=x+6+max(u,0)
            if y<d.get(n,1e9): d[n]=y; heapq.heappush(q,(y,n))
    return d
for a,b in [('东山村','瑞安'),('东山村','温州城'),('半浦','老竹'),('半浦','景山'),('景山','温州城'),('塘下','温州城')]:
    print(a,'->',b,'步兵',dist(P[a]).get(P[b],-3)/3,'回合')
dd=dist(ctr); print('从温州城走不到的陆地格',sum(1 for r in range(ROWS) for c in range(COLS) if g[r,c]!=1 and (c,r) not in dd))
open(D+'/wenzhou.bin','wb').write(bytes(h.astype('uint8').ravel())+bytes(g.astype('uint8').ravel()))
roads=[[list(cell(*pl(*p))) for p in R] for R in ([(600,816),(700,845),(728,832),(765,760),(778,700),(765,620),(745,540),(715,440),(690,335),(740,307),(754,235),(740,190),(725,130),(700,39)],[(580,785),(590,705),(645,645),(645,600),(580,572),(578,530),(598,480),(596,430),(612,370),(650,307),(635,280),(646,207),(642,140),(622,107),(622,72),(655,40)])]
print(json.dumps(roads))
