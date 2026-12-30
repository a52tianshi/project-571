import json,math,sys,numpy as np
from PIL import Image,ImageDraw,ImageFont
D=sys.argv[1]; Z=12; X0,Y0=3417,1713
def tile(x,y):
    a=np.asarray(Image.open(f'{D}/tiles2/{x}-{y}.png').convert('RGB')).astype(float); return a[...,0]*256+a[...,1]+a[...,2]/256-32768
E=np.vstack([np.hstack([tile(x,y) for x in range(X0,X0+8)]) for y in range(Y0,Y0+8)])
def px(lon,lat):
    n=2**Z*256; return (lon+180)/360*n-X0*256,(1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n-Y0*256
H,Wd=E.shape
# 水面栅格（和高程同一套像素，放大 2 倍）
K=2; wat=Image.new('L',(Wd*K,H*K),0); dw=ImageDraw.Draw(wat)
els=json.load(open(D+'/osm/water.json'))['elements']
P=lambda g:[(px(p['lon'],p['lat'])[0]*K,px(p['lon'],p['lat'])[1]*K) for p in g]
def rings(ms):
    segs=[[ (q['lon'],q['lat']) for q in m['geometry']] for m in ms if m.get('geometry')]; out=[]
    while segs:
        r=segs.pop()
        while r[0]!=r[-1]:
            for i,s in enumerate(segs):
                if s[0]==r[-1]: r+=s[1:]; break
                if s[-1]==r[-1]: r+=s[::-1][1:]; break
            else: break
            segs.pop(i)
        out.append(r)
    return out
line=[]
for e in els:
    t=e['tags']
    if t.get('waterway')=='river': line.append(e['geometry']); continue
    if t.get('natural')!='water' and t.get('waterway')!='riverbank': continue
    if e['type']=='way':
        g=P(e['geometry']); 
        if len(g)>2: dw.polygon(g,fill=255)
for e in els:
    if e['type']=='relation':
        for role,f in (('outer',255),('inner',0)):
            for r in rings([m for m in e['members'] if m.get('role')==role]):
                if len(r)>2: dw.polygon([(px(*q)[0]*K,px(*q)[1]*K) for q in r],fill=f)
# 海：沿海岸线画墙，从外海灌
wall=Image.new('L',wat.size,0); dl=ImageDraw.Draw(wall)
for e in els:
    if e['tags'].get('natural')=='coastline': dl.line(P(e['geometry']),fill=128,width=3)
sx,sy=px(120.93,27.72); ImageDraw.floodfill(wall,(int(sx*K),int(sy*K)),255)
wa=(np.asarray(wat)>0)|(np.asarray(wall)==255)
print('海占比',(np.asarray(wall)==255).mean())
KM=.5; COLS,ROWS=86,90; LON0,LAT0=120.495,27.692
kx=111.32*math.cos(math.radians(27.9)); ky=110.8
def ll(c,r): return LON0+(r+.5)*KM*.8660254/kx, LAT0+(c+.5+(.5 if r%2 else 0))*KM/ky
def cell(lon,lat):
    r=round((lon-LON0)*kx/KM/.8660254-.5); return round((lat-LAT0)*ky/KM-.5-(.5 if r%2 else 0)),r
G=np.zeros((ROWS,COLS)); W=np.zeros((ROWS,COLS))
for r in range(ROWS):
    for c in range(COLS):
        x,y=px(*ll(c,r)); k=7; s=E[int(y)-k:int(y)+k+1,int(x)-k:int(x)+k+1]; G[r,c]=max(0,s.mean())
        k=14; W[r,c]=wa[int(y*K)-k:int(y*K)+k+1,int(x*K)-k:int(x*K)+k+1].mean()
np.savez(f'{D}/wz.npz',G=G,W=W)
from collections import deque
o=np.load(D+'/old_water.npz'); OA,OB=o['a'],o['b']
def frac(lon,lat):
    if lat<28: m,x,y=OA,182+(lon-120.5)/.25*771,39+(28-lat)/.25*892
    else: m,x,y=OB,185+(lon-120.5)/.25*776,538-(lat-28)/.25*892
    x,y=int(x),int(y); lo,hi=((40,m.shape[0]) if lat<28 else (0,536)); b=m[max(lo,y-8):min(hi,y+9),max(0,x-8):x+9]
    return b.mean() if b.size else 0
O=np.array([[frac(*ll(c,r)) for c in range(COLS)] for r in range(ROWS)])
modern=W>.45; water=O>.42
# 旧图上文字盖住江面的地方，用现代江面补（瓯江全段、瑞安以西的飞云江弯道）
for r in range(ROWS):
    for c in range(COLS):
        lon,lat=ll(c,r)
        if modern[r,c] and (lat>27.945 and lon<120.875 or 120.56<lon<120.645 and 27.782<lat<27.812): water[r,c]=True
def nb(c,r):
    k=1 if r%2 else 0
    for dc,dr in((1,0),(-1,0),(k,1),(k-1,1),(k,-1),(k-1,-1)):
        if 0<=c+dc<COLS and 0<=r+dr<ROWS: yield c+dc,r+dr
def drop(m,small):   # 去掉不足 small 格的孤立小块
    seen=set()
    for r in range(ROWS):
        for c in range(COLS):
            if m[r,c] and (c,r) not in seen:
                q=deque([(c,r)]); comp=[(c,r)]; seen.add((c,r))
                while q:
                    for p in nb(*q.popleft()):
                        if m[p[1],p[0]] and p not in seen: seen.add(p); q.append(p); comp.append(p)
                if len(comp)<small:
                    for a,b in comp: m[b,a]=False
drop(water,12); land=~water; drop(land,3); water=~land
np.savez(f'{D}/wz1944.npz',G=G,W=O,water=water)
# 海岸后退距离：同一行（东西向一条线上）从陆到海的边界，按纬度取
for la in (27.92,27.88,27.84,27.80,27.76):
    f=lambda m:max((ll(*q)[0] for q in [(cell(120.495+i*.005,la)) for i in range(82)] if 0<=q[0]<COLS and 0<=q[1]<ROWS and not m[q[1],q[0]]),default=0)
    print('纬度',la,'海岸：1944 东经%.3f 现代 %.3f 差 %.1f 公里'%(f(water),f(modern),(f(modern)-f(water))*kx))
gain=(water&~modern).sum()*.2165; print('1944 年是水、现在是陆：%.0f 平方公里'%gain)
CITY=[(604,450),(660,437),(670,441),(687,482),(686,500),(685,510),(659,510),(655,495),(632,491)]
CITY=[(120.5+(x-185)/776*.25,28+(538-y)/892*.25) for x,y in CITY]
pl=lambda x,y:(120.5+(x-182)/771*.25,28-(y-39)/892*.25)
JA=[pl(*p) for p in[(546,786),(570,784),(612,812),(608,830),(570,833)]]
def inside(p,P):
    k=False
    for (a,b),(c_,e) in zip(P,P[1:]+P[:1]):
        if (b>p[1])!=(e>p[1]) and p[0]<(c_-a)*(p[1]-b)/(e-b)+a: k=not k
    return k
S=12.0; dx=S*3**.5; dy=S*1.5    # 画面：东→x（行），北→上（列）
IW,IH=int(dy*ROWS+S),int(dx*(COLS+.5)+2)
im=Image.new('RGB',(IW,IH),(20,24,30)); d=ImageDraw.Draw(im)
def pos(lon,lat): return ((lon-LON0)*kx/KM/.8660254-.5)*dy+S, IH-1-((lat-LAT0)*ky/KM-.5)*dx-dx/2
def cen(c,r): return r*dy+S, IH-1-(c+(.5 if r%2 else 0))*dx-dx/2
def col(h):
    st=[(0,(178,196,140)),(15,(168,188,128)),(60,(196,190,130)),(150,(186,152,98)),(350,(148,108,74)),(700,(112,80,62)),(1200,(235,230,225))]
    for (a,x),(b,y) in zip(st,st[1:]):
        if h<=b: t=(h-a)/(b-a); return np.array([p+(q-p)*t for p,q in zip(x,y)])
    return np.array(st[-1][1])
towns=[]
for r in range(ROWS):
    for c in range(COLS):
        lon,lat=ll(c,r); x,y=cen(c,r)
        gw=G[r,c]-G[max(r-1,0),c]; gn=G[r,min(c+1,COLS-1)]-G[r,c]
        sh=np.clip(1+(gw-gn)*.0022,.72,1.25)
        k=(74,124,168) if water[r,c] else tuple(int(v) for v in np.clip(col(G[r,c])*sh,0,255))
        if not water[r,c] and (inside((lon,lat),CITY) or inside((lon,lat),JA)): k=(150,92,92); towns.append((c,r))
        d.polygon([(x+S*math.cos(math.radians(60*i)),y+S*math.sin(math.radians(60*i))) for i in range(6)],fill=k,outline=tuple(int(v*.88) for v in k))
print('城区格',len([t for t in towns if t[0]>50]),'瑞安',len([t for t in towns if t[0]<50]))
# 现代海岸：只画 1944 年是水、现在是陆的外边界
for r in range(ROWS):
    for c in range(COLS):
        if water[r,c] and not modern[r,c]:
            x,y=cen(c,r)
            for a,b in nb(c,r):
                if modern[b,a]:
                    X,Y=cen(a,b); mx,my=(x+X)/2,(y+Y)/2; ux,uy=(Y-y)/dx*S*.38,-(X-x)/dx*S*.38; d.line((mx-ux,my-uy,mx+ux,my+uy),fill=(235,240,245),width=2)
E_=[(600,816),(700,845),(728,832),(765,760),(778,700),(765,620),(745,540),(715,440),(690,335),(740,307),(754,235),(740,190),(725,130),(700,39)]
W_=[(580,785),(590,705),(645,645),(645,600),(580,572),(578,530),(598,480),(596,430),(612,370),(650,307),(635,280),(646,207),(642,140),(622,107),(622,72),(655,40)]
for R in(E_,W_):
    q=[pos(*pl(*p)) for p in R]+[pos(120.66,28.008)]; d.line(q,fill=(255,240,170),width=5); d.line(q,fill=(170,50,40),width=2)
import glob
F=next(f for f in ['/System/Library/Fonts/PingFang.ttc','/System/Library/Fonts/Hiragino Sans GB.ttc','/System/Library/Fonts/STHeiti Medium.ttc'] if glob.glob(f)); f1=ImageFont.truetype(F,34); f2=ImageFont.truetype(F,21)
def lab(t,lon,lat,f=f2,fill='white',dot=True,o=(9,-13)):
    x,y=pos(lon,lat)
    if dot: d.ellipse((x-5,y-5,x+5,y+5),fill=(215,40,40),outline='white',width=2)
    d.text((x+o[0],y+o[1]),t,font=f,fill=fill,stroke_width=3,stroke_fill=(25,25,25))
lab('温州城',120.646,28.019,f1,o=(-135,-58)); lab('瑞安县城',*pl(580,810),f1,o=(-165,-20))
for t,x,y,o in [('塘下',765,630,0),('莘塍',722,803,0),('白象',724,308,0),('老竹',425,317,1),('寺前街（永中）',1175,297,1),('宁村所城',1240,300,2),('状元桥',979,127,2),('梅头所城',998,627,1),('海安所城',900,643,1),('沙园城',612,1002,1),('东山村',628,881,2),('桐溪',310,452,1),('瞿溪',271,83,1),('陶山',141,594,1),('仙降',318,783,2),('白门',602,362,1),('半浦',445,599,0)]:
    w=21*len(t); lab(t,*pl(x,y),o=[(9,-13),(-w-9,-13),(9,2)][o])
lab('景山（莲花心一带）',120.62,28.001,o=(-190,6))
B=(205,230,255)
for t,lo,la in [('瓯  江',120.73,28.028),('飞云江',120.70,27.735),('大 罗 山',120.735,27.90),('东  海',120.865,27.76),('灵昆岛',120.88,27.965)]: lab(t,lo,la,f1,(255,236,200) if t[-1] in '山岛' else B,False,(-60,-18))
d.polygon([(IW-60,40),(IW-76,88),(IW-60,76),(IW-44,88)],fill='white',outline='black'); d.text((IW-76,92),'北',font=f1,fill='white',stroke_width=3,stroke_fill='black')
x0,y0=40,IH-40; L=5/KM/.8660254*dy; d.line((x0,y0,x0+L,y0),fill='white',width=5); d.text((x0,y0-68),'白虚线：今天的海岸',font=f2,fill='white',stroke_width=3,stroke_fill='black'); d.text((x0,y0-34),'5 公里',font=f2,fill='white',stroke_width=3,stroke_fill='black')
im.save(D+'/north1944.png'); im.resize((IW*3//4,IH*3//4),Image.LANCZOS).save(D+'/north1944_s.png'); print(im.size,'最高',round(G.max()))
for n,p in {'温州城':(120.655,28.017),'瑞安':(120.647,27.779),'景山':(120.617,28.0)}.items(): c,r=cell(*p); print(n,(c,r),round(G[r,c]))
