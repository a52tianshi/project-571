# 用法：west_roads.py <工作目录> <输出 roads.txt>。1944 年图上城西的公路（像素描点）→ 新图格子
import sys,math,numpy as np
D,OUT=sys.argv[1:3]; COLS,ROWS=84,62; KM=.5; kx=111.32*math.cos(math.radians(27.9)); ky=110.8; LON0,LATN=120.445,28.145
b=np.frombuffer(open(D+'/west_raw.bin','rb').read(),np.uint8); h=b[:COLS*ROWS].reshape(ROWS,COLS).astype(int); g=b[COLS*ROWS:].reshape(ROWS,COLS)
def ll(c,r): return LON0+(c+.5+(.5 if r%2 else 0))*KM/kx, LATN-(r+.5)*KM*.8660254/ky
def cell(p):
    return min(((c,r) for r in range(ROWS) for c in range(COLS) if g[r,c]!=1),key=lambda q:((ll(*q)[0]-p[0])*kx)**2+((ll(*q)[1]-p[1])*ky)**2)
yj=lambda x,y:(120.5+(x-185)/776*.25,28+(538-y)/892*.25)
py=lambda x,y:(120.5+(x-182)/771*.25,28-(y-39)/892*.25)
old=lambda c,r:(120.495+(r+.5)*KM*.8660254/kx,27.692+(c+.5+(.5 if r%2 else 0))*KM/ky)
R=[[yj(*p) for p in[(20,50),(60,58),(130,72),(210,75),(255,60),(310,58),(330,80),(340,130),(348,178),(370,182),(385,208),(430,232),(438,260),(447,320),(452,385),(470,420),(480,455),(520,472),(560,463),(608,455)]],
   [yj(*p) for p in[(130,72),(125,110),(150,150),(170,185),(185,205),(200,240),(182,289),(240,290),(300,297),(305,330),(300,375),(278,405),(270,430),(240,465),(248,505)]]+[py(*p) for p in[(250,50),(268,84),(305,72),(340,92),(373,108),(395,130),(412,170),(430,175),(450,140),(485,110),(520,98),(535,60),(570,60),(597,50)]]+[yj(625,497)],
   [old(*p) for p in[(51,42),(55,43),(58,42),(62,41),(67,39),(70,36)]]]
out=[]; 
for r in R:
    o=[]
    for p in r:
        q=cell(p)
        if not o or o[-1]!=q: o.append(q)
    out.append(o)
def path(a,b):
    ax=lambda p:(p[0]-(p[1]-p[1]%2)//2,p[1]); (q0,r0),(q1,r1)=ax(a),ax(b); N=max(abs(q0-q1),abs(r0-r1),abs(q0+r0-q1-r1)); L=[]
    for i in range(N+1):
        q,r=q0+(q1-q0)*i/N+1e-6,r0+(r1-r0)*i/N+1e-6; t=-q-r; rq,rr,rt=round(q),round(r),round(t)
        if abs(rq-q)>abs(rr-r) and abs(rq-q)>abs(rt-t): rq=-rr-rt
        elif abs(rr-r)>abs(rt-t): rr=-rq-rt
        L.append((rq+(rr-rr%2)//2,rr))
    return L
for r in out:
    L=[q for a,b in zip(r,r[1:]) for q in path(a,b)]
    bad=[q for q in L if g[q[1],q[0]]==1]; steep=[(a,b,int(abs(h[a[1],a[0]]-h[b[1],b[0]]))*10) for a,b in zip(L,L[1:]) if abs(h[a[1],a[0]]-h[b[1],b[0]])>6]
    print(len(L),'格 水上',bad,'陡',steep)
open(OUT,'w').write('roads: &[\n'+''.join('        &['+', '.join(map(str,r))+'],\n' for r in out)+'    ],\n    data:')
print(open(OUT).read())
for n,p in {'藤桥':yj(182,289),'宝昌岭头':yj(308,293),'馒头处':yj(278,405),'岩门村':yj(448,341),'瞿溪':py(270,84),'白塔地':py(350,53),'任桥':py(373,108),'阳岙':py(525,84),'会路':py(597,50),'上戍':yj(222,188),'仰义':(120.587,28.059)}.items():
    q=cell(p); print(n,q,h[q[1],q[0]]*10)
