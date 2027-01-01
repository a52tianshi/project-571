# 从欧空局 WorldCover 的云优化 TIFF 里只取约 80 米一个像素的缩略层
import sys; sys.path.append(sys.argv[2])
import struct, zlib, sys, subprocess, concurrent.futures as cf
import numpy as np
B='https://esa-worldcover.s3.eu-central-1.amazonaws.com/v200/2021/map/ESA_WorldCover_10m_2021_v200_%s_Map.tif'
def rng(u,a,n):
    for _ in range(4):
        r=subprocess.run(['curl','-sf','-m','40','-r',f'{a}-{a+n-1}',u],capture_output=True).stdout
        if len(r)==n: return r
    raise SystemExit('取不到 '+u)
def one(t):
    u=B%t; h=rng(u,0,400000); assert h[:4]==b'II*\0',h[:8]
    off=struct.unpack('<I',h[4:8])[0]; best=None
    while off:
        n=struct.unpack('<H',h[off:off+2])[0]; T={}
        for i in range(n):
            e=h[off+2+12*i:off+14+12*i]; tag,ty,c=struct.unpack('<HHI',e[:8]); sz={1:1,2:1,3:2,4:4,5:8,12:8}.get(ty,1)
            if sz*c<=4: raw=e[8:8+sz*c]
            else:
                p=struct.unpack('<I',e[8:12])[0]; raw=h[p:p+sz*c] if p+sz*c<=len(h) else rng(u,p,sz*c)
            if ty in(3,4): T[tag]=struct.unpack('<%d%s'%(c,'H' if ty==3 else 'I'),raw)
        off=struct.unpack('<I',h[off+2+12*n:off+6+12*n])[0]
        W=T[256][0]
        if W==4500: best=T
        print(t,W,T[257][0],'压缩',T[259][0],'预测',T.get(317),flush=True)
    T=best; W,H,tw,th=T[256][0],T[257][0],T[322][0],T[323][0]; a=np.zeros((H+th,W+tw),np.uint8); nx=(W+tw-1)//tw
    def f(i):
        if T[325][i]: 
            b=np.frombuffer(zlib.decompress(rng(u,T[324][i],T[325][i])),np.uint8).reshape(th,tw)
            if T.get(317,(1,))[0]==2: b=np.cumsum(b,1,dtype=np.uint8)
            y,x=divmod(i,nx); a[y*th:y*th+th,x*tw:x*tw+tw]=b
    with cf.ThreadPoolExecutor(6) as ex: list(ex.map(f,range(len(T[324]))))
    return a[:H,:W]
r=[np.hstack([one('N30E117'),one('N30E120')]),np.hstack([one('N27E117'),one('N27E120')])]
m=np.vstack(r); np.save(sys.argv[1],m); print(m.shape,dict(zip(*[x.tolist() for x in np.unique(m,return_counts=True)])))
