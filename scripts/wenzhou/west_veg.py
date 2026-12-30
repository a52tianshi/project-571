# 用法：veg.py <工作目录> <wenzhou.bin> 0.24 0.3 <campaign.rs>；工作目录 old/ 放 1944 年图裁片，veg/wc.tif 是
# https://esa-worldcover.s3.eu-central-1.amazonaws.com/v200/2021/map/ESA_WorldCover_10m_2021_v200_N27E120_Map.tif（50 MB，CC BY 4.0）
# 每格植被：水田取自 1944 年图的「Rice field」蓝斜线；树林按今天的地表覆盖（ESA WorldCover 2021）+ 海拔推测
import sys,struct,zlib,math,numpy as np
from PIL import Image,ImageDraw,ImageFont
D=sys.argv[1]; COLS,ROWS=84,62
bin_=np.frombuffer(open(sys.argv[2],'rb').read(),np.uint8); h=bin_[:COLS*ROWS].reshape(ROWS,COLS).astype(int); g=(bin_[COLS*ROWS:].reshape(ROWS,COLS)&15).astype(int).copy(); g[g>3]=0
KM=.5; LON0,LATN=120.445,28.145; kx=111.32*math.cos(math.radians(27.9)); ky=110.8
def ll(c,r): return LON0+(c+.5+(.5 if r%2 else 0))*KM/kx, LATN-(r+.5)*KM*.8660254/ky
# --- WorldCover：只解用得到的瓦片
f=open(D+'/veg/wc.tif','rb'); f.seek(4); off,=struct.unpack('<I',f.read(4)); f.seek(off); n,=struct.unpack('<H',f.read(2)); tags={}
for e in [f.read(12) for _ in range(n)]:
    t,ty,c=struct.unpack('<HHI',e[:8]); sz={1:1,2:1,3:2,4:4,5:8,12:8,16:8}.get(ty,1); tags[t]=(ty,c,e[8:12],sz)
def val(t):
    ty,c,v,sz=tags[t]
    if sz*c>4: f.seek(struct.unpack('<I',v)[0]); v=f.read(sz*c)
    return struct.unpack('<%d%s'%(c,{1:'B',3:'H',4:'I',12:'d',16:'Q'}[ty]),v[:sz*c])
Wd,Ht,tw,th=val(256)[0],val(257)[0],val(322)[0],val(323)[0]; offs,cnt=val(324),val(325); pred=val(317)[0] if 317 in tags else 1
print('tif',Wd,Ht,tw,th,'预测',pred); cache={}
def tile(x,y):
    k=y*math.ceil(Wd/tw)+x
    if k not in cache:
        f.seek(offs[k]); a=np.frombuffer(zlib.decompress(f.read(cnt[k])),np.uint8).reshape(th,tw)
        cache[k]=np.cumsum(a,1,dtype=np.uint8) if pred==2 else a
    return cache[k]
def cover(lon,lat):   # 该格 500 米方块里各类占比：10 树 20 灌木 30 草 40 耕地 50 建筑
    dx,dy=KM/2/kx,KM/2/ky; s=[]
    for i in range(13):
        for j in range(13):
            x=int((lon-dx+2*dx*i/12-120)/3*Wd); y=int((30-(lat-dy+2*dy*j/12))/3*Ht); s.append(tile(x//tw,y//th)[y%th,x%tw])
    s=np.array(s); return (s==10).mean(),((s==20)|(s==30)).mean()
T=np.array([[cover(*ll(c,r))[0] for c in range(COLS)] for r in range(ROWS)])
# --- 旧图水田：浅蓝斜线的密度
def hatch(p):
    a=np.asarray(Image.open(p).convert('RGB')).astype(int); r,g_,b=a[...,0],a[...,1],a[...,2]; return a,r,g_,b
A,r1,g1,b1=hatch(D+'/old/py_c.jpg'); B,r2,g2,b2=hatch(D+'/old/yj_c.jpg')
ha=(b1-r1>6)&(b1>165); hb=(b2-r2>-16)&(r2>165)&(g2>170); oa=(r1-b1>75)&(r1>190); ob=(r2-b2>70)&(r2>150)
def frac(m,o,lon,lat):
    M=m if lat<28 else o
    x,y=(182+(lon-120.5)/.25*771,39+(28-lat)/.25*892) if lat<28 else (185+(lon-120.5)/.25*776,538-(lat-28)/.25*892)
    x,y=int(x),int(y); b=M[max(0,y-11):y+12,max(0,x-11):x+12]; return b.mean() if b.size>200 else 0
H=np.array([[frac(ha,hb,*ll(c,r)) for c in range(COLS)] for r in range(ROWS)]); C=np.array([[frac(oa,ob,*ll(c,r)) for c in range(COLS)] for r in range(ROWS)])
land=g==0
print('斜线密度分位',np.percentile(H[land],[5,25,50,75,95]).round(2),'平地',np.percentile(H[land&(h<=1)],[5,25,50,75,95]).round(2),'山',np.percentile(H[land&(h>8)],[5,50,95]).round(2))
np.savez(D+'/veg/raw_west.npz',T=T,H=H,C=C)
NB=float(sys.argv[3]); south=np.array([[ll(c,r)[1]<28 for c in range(COLS)] for r in range(ROWS)])
print('北幅平地斜线密度',np.percentile(H[land&(h<=1)&~south],[5,25,50,75,95]).round(2),'北幅山',np.percentile(H[land&(h>8)&~south],[5,50,95]).round(2))
paddy=land&(h<=3)&(H>np.where(south,NB,float(sys.argv[4])))
def around(m,r,c):
    k=1 if r%2 else 0; return [m[r+dr,c+dc] for dc,dr in((1,0),(-1,0),(k,1),(k-1,1),(k,-1),(k-1,-1)) if 0<=c+dc<COLS and 0<=r+dr<ROWS]
for _ in range(2):   # 地名、道路压住的小洞补平，孤立的单格去掉
    n=np.array([[sum(around(paddy,r,c)) for c in range(COLS)] for r in range(ROWS)]); paddy=land&(h<=3)&((n>=4)|(paddy&(n>=2)))
import re
src=open(sys.argv[5]).read(); src=src[src.index('roads: &['):]; src=src[:src.index('data:')]
road=set()
for line in re.findall(r'&\[((?:\(\d+, \d+\),? ?)+)\]',src):
    pts=[tuple(map(int,p)) for p in re.findall(r'\((\d+), (\d+)\)',line)]
    ax=lambda p:(p[0]-(p[1]-p[1]%2)//2,p[1])
    for a,b in zip(pts,pts[1:]):
        (q0,r0),(q1,r1)=ax(a),ax(b); N=max(abs(q0-q1),abs(r0-r1),abs(q0+r0-q1-r1))
        for i in range(N+1):
            q,r=q0+(q1-q0)*i/N+1e-6,r0+(r1-r0)*i/N+1e-6; t=-q-r; rq,rr,rt=round(q),round(r),round(t)
            if abs(rq-q)>abs(rr-r) and abs(rq-q)>abs(rt-t): rq=-rr-rt
            elif abs(rr-r)>abs(rt-t): rr=-rq-rt
            road.add((rq+(rr-rr%2)//2,rr))
print('公路格',len(road))
# 公路贴着山脚、河谷走，格子平均海拔偏高：沿路每格最多升降 40 米，超出的削低
lines=[]
for line in re.findall(r'&\[((?:\(\d+, \d+\),? ?)+)\]',src):
    pts=[tuple(map(int,p)) for p in re.findall(r'\((\d+), (\d+)\)',line)]; L=[]
    ax=lambda p:(p[0]-(p[1]-p[1]%2)//2,p[1])
    for a,b in zip(pts,pts[1:]):
        (q0,r0),(q1,r1)=ax(a),ax(b); N=max(abs(q0-q1),abs(r0-r1),abs(q0+r0-q1-r1))
        for i in range(N+1):
            q,r=q0+(q1-q0)*i/N+1e-6,r0+(r1-r0)*i/N+1e-6; t=-q-r; rq,rr,rt=round(q),round(r),round(t)
            if abs(rq-q)>abs(rr-r) and abs(rq-q)>abs(rt-t): rq=-rr-rt
            elif abs(rr-r)>abs(rt-t): rr=-rq-rt
            L.append((rq+(rr-rr%2)//2,rr))
    lines.append(L)
h=h.copy()
for _ in range(20):
    for L in lines:
        for K in (L,L[::-1]):
            for (a,b),(c,d_) in zip(K,K[1:]): h[d_,c]=min(h[d_,c],h[b,a]+4)
wood=land&~paddy&(T>=.6)&(h>=20); scrub=land&~paddy&~wood&((T>=.35)|(h>=5))
out=g.copy(); out[paddy]=4; out[scrub]=5; out[wood]=6
for c,r in road:      # 公路两边总有干地、路堑：路过的格子不算水田树林
    if out[r,c]>3: out[r,c]=0
for n,(c,r) in {'藤桥':(10,19),'景山':(34,36),'瞿溪':(16,39)}.items(): print(n,out[r,c],h[r,c]*10,T[r,c].round(2))
open(D+'/wenzhou_west.bin','wb').write(bytes(h.astype('uint8').ravel())+bytes(out.astype('uint8').ravel()))
print({k:int((out==v).sum()) for k,v in dict(空地=0,水=1,城=2,镇=3,水田=4,疏林=5,密林=6).items()})
np.save(D+'/veg/west.npy',out)
S=9; dx=S*1.7320508; H_=int(S*1.5*ROWS+40); W_=int(dx*(COLS+1)+30); im=Image.new('RGB',(W_,H_),(20,20,24)); d=ImageDraw.Draw(im)
col={0:(200,196,150),1:(70,120,170),2:(190,80,60),3:(190,80,60),4:(140,185,175),5:(150,165,85),6:(50,105,55)}
for r in range(ROWS):
    for c in range(COLS):
        x=20+dx*(c+.5+(.5 if r%2 else 0)); y=20+S*1.5*r; k=1-min(h[r,c],70)/160
        d.polygon([(x+S*math.cos(math.radians(60*i+30)),y+S*math.sin(math.radians(60*i+30))) for i in range(6)],fill=tuple(int(v*k) for v in col[out[r,c]]))
im.save(D+'/veg/west.png'); print(im.size)
