"""Read-only measurements of the original screenshots. Requires Pillow."""
from pathlib import Path
from PIL import Image

assets = Path(__file__).resolve().parent.parent / "assets"
def pixel_count(first,second,rect):
    x0,y0,x1,y1 = rect
    with Image.open(assets/(first+'.png')) as a, Image.open(assets/(second+'.png')) as b:
        assert a.size == b.size and a.mode == b.mode
        px,py=a.load(),b.load()
        print(first,second,rect,'different_pixels',sum(px[x,y] != py[x,y] for y in range(y0,y1) for x in range(x0,x1)))

pixel_count('44-tab-24','44-tab-25',(0,93,54,360))
pixel_count('46-mask-target','47-layer-target',(1035,288,1278,360))

def luminance(rgb):
    def linear(c):
        v=c/255
        return v/12.92 if v<=0.04045 else ((v+0.055)/1.055)**2.4
    return sum(linear(c)*w for c,w in zip(rgb,[0.2126,0.7152,0.0722]))

def contrast(a,b):
    x,y=sorted((luminance(a),luminance(b)))
    print('#%02X%02X%02X'%a,'vs','#%02X%02X%02X'%b,'contrast',round((y+0.05)/(x+0.05),2))

with Image.open(assets/'08-selection.png') as im:
    active=im.getpixel((290,79))[:3]
    adjacent=im.getpixel((332,79))[:3]
    text=(241,238,230)
    found=[(x,y) for x in range(275,325) for y in range(58,80) if im.getpixel((x,y))[:3] == text]
    print('08-selection text sample',found[:1])
    contrast(active,adjacent)
    contrast(text,active)
