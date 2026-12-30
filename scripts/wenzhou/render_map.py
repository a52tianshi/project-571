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
water=W>.45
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
town=[(120.655,28.017,1.5),(120.647,27.779,.9)]
for r in range(ROWS):
    for c in range(COLS):
        lon,lat=ll(c,r); x,y=cen(c,r)
        gw=G[r,c]-G[max(r-1,0),c]; gn=G[r,min(c+1,COLS-1)]-G[r,c]
        sh=np.clip(1+(gw-gn)*.0022,.72,1.25)
        k=(74,124,168) if water[r,c] else tuple(int(v) for v in np.clip(col(G[r,c])*sh,0,255))
        if not water[r,c] and any(math.hypot((lon-a)*kx,(lat-b)*ky)<q for a,b,q in town): k=(150,92,92)
        d.polygon([(x+S*math.cos(math.radians(60*i)),y+S*math.sin(math.radians(60*i))) for i in range(6)],fill=k,outline=tuple(int(v*.88) for v in k))
for g in line: d.line([pos(p['lon'],p['lat']) for p in g],fill=(74,124,168),width=2)
road=[(120.647,27.785),(120.672,27.787),(120.688,27.826),(120.668,27.872),(120.672,27.90),(120.678,27.932),(120.677,27.975),(120.66,28.005)]
d.line([pos(*p) for p in road],fill=(255,240,170),width=5); d.line([pos(*p) for p in road],fill=(150,60,40),width=2)
import glob
F=next(f for f in ['/System/Library/Fonts/PingFang.ttc','/System/Library/Fonts/Hiragino Sans GB.ttc','/System/Library/Fonts/STHeiti Medium.ttc'] if glob.glob(f)); f1=ImageFont.truetype(F,34); f2=ImageFont.truetype(F,21)
def lab(t,lon,lat,f=f2,fill='white',dot=True,o=(9,-13)):
    x,y=pos(lon,lat)
    if dot: d.ellipse((x-5,y-5,x+5,y+5),fill=(215,40,40),outline='white',width=2)
    d.text((x+o[0],y+o[1]),t,font=f,fill=fill,stroke_width=3,stroke_fill=(25,25,25))
lab('温州城',120.655,28.017,f1,o=(12,-20)); lab('瑞安县城',120.647,27.779,f1,o=(-150,-20))
for n,a,b in [('景山（莲花心一带）',120.617,28.0),('梧田',120.679,27.977),('南白象',120.68,27.931),('仙岩',120.672,27.878),('塘下',120.69,27.824),('莘塍',120.675,27.787),('状元',120.76,27.974),('永中',120.811,27.922),('瞿溪',120.53,27.989),('丽岙',120.634,27.901)]: lab(n,a,b,o=(-190,-30) if n[0]=='景' else ((-50,-13) if n=='丽岙' else (9,-13)))
B=(205,230,255)
for n,a,b in [('瓯  江',120.70,28.043),('飞云江',120.60,27.757),('大 罗 山',120.735,27.90),('东  海',120.85,27.75)]: lab(n,a,b,f1,(255,236,200) if '山' in n else B,False,(-60,-18))
d.polygon([(IW-60,40),(IW-76,88),(IW-60,76),(IW-44,88)],fill='white',outline='black'); d.text((IW-76,92),'北',font=f1,fill='white',stroke_width=3,stroke_fill='black')
x0,y0=40,IH-40; L=5/KM/.8660254*dy; d.line((x0,y0,x0+L,y0),fill='white',width=5); d.text((x0,y0-34),'5 公里',font=f2,fill='white',stroke_width=3,stroke_fill='black')
im.save(D+'/north.png'); im.resize((IW*3//4,IH*3//4),Image.LANCZOS).save(D+'/north_s.png'); print(im.size,'最高',round(G.max()))
for n,p in {'温州城':(120.655,28.017),'瑞安':(120.647,27.779),'景山':(120.617,28.0)}.items(): c,r=cell(*p); print(n,(c,r),round(G[r,c]))
