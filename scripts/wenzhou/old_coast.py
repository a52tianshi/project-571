# 从 1944 年图上提取水面，配准到经纬度；输出叠图核对
import sys,numpy as np
from PIL import Image,ImageFilter,ImageDraw
D=sys.argv[1]
A=Image.open(D+'/old/py_c.jpg').convert('RGB'); B=Image.open(D+'/old/yj_c.jpg').convert('RGB')
def blue(im,thr,k):
    a=np.asarray(im.filter(ImageFilter.MedianFilter(k))).astype(int); r,g,b=a[...,0],a[...,1],a[...,2]
    return (b-r>thr)&(b>120)
wa=blue(A,45,9); wb=None
_b=np.asarray(B.filter(ImageFilter.MedianFilter(5))).astype(int)
print('河色样本',[tuple(_b[y,x]) for x,y in((700,470+(-60)),(580,440),(1000,445),(470,250),(400,150))],'稻田',[tuple(_b[y,x]) for x,y in((560,500),(1500,400),(760,510))])
wb=(_b[...,0]>140)&(_b[...,0]<206)&(_b[...,2]-_b[...,0]>8)&(_b[...,1]>180)

def clean(m,n):   # 去掉小碎块（水田线、文字）；补小洞
    im=Image.fromarray((m*255).astype('uint8')); 
    im=im.filter(ImageFilter.MaxFilter(5)).filter(ImageFilter.MinFilter(5)).filter(ImageFilter.MinFilter(n)).filter(ImageFilter.MaxFilter(n)); return np.asarray(im)>127
wa=clean(wa,7); wb=clean(wb,11)
# 像素 -> 经纬度（30'、45' 经线和 28°00'、27°45' 纬线量出）
def pyx(lon,lat): return 182+(lon-120.5)/.25*771, 39+(28-lat)/.25*892
def yjx(lon,lat): return 185+(lon-120.5)/.25*776, 538-(lat-28)/.25*892
np.savez(D+'/old_water.npz',a=wa,b=wb)
for n,im,m in(('a',A,wa),('b',B,wb)):
    o=np.asarray(im).astype(float).copy(); o[m]=o[m]*.35+np.array([255,0,160])*.65; Image.fromarray(o.astype('uint8')).save(f'{D}/old/ov_{n}.png')
s=Image.new('RGB',(1600,1855)); s.paste(Image.open(D+'/old/ov_b.png'),(0,0)); s.paste(Image.open(D+'/old/ov_a.png'),(0,575)); s.save(D+'/old/ov.png')
