"""各县真实建成区占哪些格 → towns.json（三省图改名放成 towns_three.json）。用法：python3 -I town.py <numpy、PIL 目录> <工作目录，里面有 get.py 取的 wc.npy> <Natural Earth 目录> <zhejiang.map>
数据：ESA WorldCover 2021 v200（CC BY 4.0，© ESA WorldCover project / 含 Copernicus Sentinel 数据）。从县城中心连片往外找，相邻两县连成一片时按离谁近分。"""
import sys; sys.path.append(sys.argv[1])
import numpy as np, math, json, gzip, struct, collections
from PIL import Image, ImageDraw
D,NE,MAP=sys.argv[2:5]
P1,P2,P0,L0=[math.radians(v) for v in (25,47,35,105)]
NN=(math.sin(P1)+math.sin(P2))/2; CC=math.cos(P1)**2+2*NN*math.sin(P1); RE=6371.; R0=RE*math.sqrt(CC-2*NN*math.sin(P0))/NN
def fwd(lon,lat):
    lon,lat=np.radians(lon),np.radians(lat); r=RE*np.sqrt(CC-2*NN*np.sin(lat))/NN; t=NN*(lon-L0); return r*np.sin(t),R0-r*np.cos(t)
DX,DY=.5,.5*math.sqrt(3)/2
f=[f for f in json.load(open(NE+'/ne_10m_admin_1_states_provinces.json'))['features'] if f['properties'].get('iso_3166_2')=='CN-ZJ'][0]
g=f['geometry']; po=[g['coordinates']] if g['type']=='Polygon' else g['coordinates']
p=np.concatenate([np.array(q[0])[:,:2] for q in po if max(a[1] for a in q[0])>18.1]); x,y=fwd(p[:,0],p[:,1]); X0,Y1=x.min()-5,y.max()+5
b=gzip.open(MAP).read(); C,R=struct.unpack('<II',b[:8]); ground=np.frombuffer(b,np.uint8,C*R,8+C*R).reshape(R,C); ex=json.loads(b[8+2*C*R:])
X0,Y1=ex.get('origin',(X0,Y1)); m=np.load(D+'/wc.npy',mmap_mode='r'); tot=np.zeros(C*R); bu=np.zeros(C*R); S=6/9000
lon=123-(m.shape[1]-np.arange(m.shape[1])-.5)*S   # 右上角是东经 123、北纬 33
for i in range(0,m.shape[0],500):
    la=33-(np.arange(i,i+500)+.5)*S; LO,LA=np.meshgrid(lon,la); X,Y=fwd(LO,LA); r=np.floor((Y1-Y)/DY).astype(int); c=np.floor((X-X0)/DX-.5*(r&1)).astype(int)
    ok=(r>=0)&(r<R)&(c>=0)&(c<C); k=(r*C+c)[ok]; v=m[i:i+500][ok]; tot+=np.bincount(k,minlength=C*R); bu+=np.bincount(k[v==50],minlength=C*R)
fr=(bu/np.maximum(tot,1)).reshape(R,C); np.save(D+'/frac.npy',fr)
T=ex['counties']
def cube(c,r): q=c-(r-(r&1))//2; return q,r
cc,rr=np.meshgrid(np.arange(C),np.arange(R)); q=cc-(rr-(rr&1))//2
dist=np.full((R,C),9999); near=np.zeros((R,C),int)
for i,t in enumerate(T):
    a,b_=cube(t[1],t[2]); d=(abs(q-a)+abs(rr-b_)+abs(q+rr-a-b_))//2; z=d<dist; dist[z]=d[z]; near[z]=i
def nb(c,r): o=r&1; return [(c+1,r),(c-1,r),(c-1+o,r-1),(c+o,r-1),(c-1+o,r+1),(c+o,r+1)]
land=~np.isin(ground,(1,8)); res={}
def town(i,th):
    t=T[i]; U=lambda c,r: 0<=c<C and 0<=r<R and fr[r,c]>=th and land[r,c] and near[r,c]==i
    s=[(dist[r,c],c,r) for r in range(t[2]-8,t[2]+9) for c in range(t[1]-8,t[1]+9) if U(c,r)]
    if not s: return []
    _,c,r=min(s); seen={(c,r)}; Q=collections.deque(seen); out=[]
    while Q:
        e=Q.popleft(); out.append(e)
        for n in nb(*e):
            if n not in seen and U(*n): seen.add(n); Q.append(n)
    return out
res={}; loose=[]
for i,t in enumerate(T):
    for th in (.5,.4,.3):                 # 过半是建筑；不到 12 格的小县城放宽
        o=town(i,th)
        if len(o)>=12: break
    if th<.5: loose.append((t[0],th,len(o)))
    res[t[0]]=sorted([int(c),int(r)] for c,r in set(o)|{(t[1],t[2])})
z=sorted((len(v),k) for k,v in res.items()); print('放宽的',loose); print('最小',z[:6],'中位',z[40],'最大',z[-5:],'共',sum(x[0] for x in z))
print('中心 5 格以内装得下整个城区的县',sum(all(dist[r,c]<=5 for c,r in v) for v in res.values()))
json.dump(res,open(D+'/towns.json','w'),ensure_ascii=False,separators=(',',':'))
im=np.zeros((R,C,3),np.uint8); im[land]=(90,110,80); im[ground==1]=(50,75,110); im[land]=(im[land]*(1-fr[land][:,None])+np.array((230,230,230))*fr[land][:,None]).astype(np.uint8)
for o in res.values():
    for c,r in o: im[r,c]=(235,70,50)
im=Image.fromarray(im).resize((C*2,int(R*2*.866)),0); d=ImageDraw.Draw(im)
for t in T: x,y=t[1]*2,t[2]*2*.866; d.ellipse([x-3,y-3,x+3,y+3],outline=(255,255,0))
im.save(D+'/out/town.png')
