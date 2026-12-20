"""После приёма — freely timed dark ambient, one 264 second circuit.
All sources made from oscillators, noise and resonators. No sample playback.
"""
from pathlib import Path
import numpy as np
from scipy.signal import butter, sosfilt, resample_poly, iirpeak, lfilter
import soundfile as sf
import pedalboard as fx

Path('build').mkdir(exist_ok=True)
rng=np.random.default_rng(3240)
R=14700
L=264
N=L*R
pi=2*np.pi
def buf():return np.zeros((N,2),'f')
def time(d):return np.arange(round(R*d))/R
def fade(t):return .5-.5*np.cos(np.pi*np.clip(t,0,1))
def window(t,a,b):return fade(t/a)*fade((t[-1]-t)/b)
def layer(bus,start,x,vol,p=0):
    k=round(start*R)%N
    if x.ndim==1:x=x[:,None]
    y=(x*vol*np.sqrt([1-p,1+p])).astype('f')
    n=min(N-k,len(x));bus[k:k+n]+=y[:n]
    if n<len(y):bus[:len(y)-n]+=y[n:]
def noise(t,lo,hi):
    x=rng.standard_normal(len(t))
    y=sosfilt(butter(2,[lo,hi],fs=R,btype='bandpass',output='sos'),x)
    return y/np.std(y)
def reson(t,f,q):
    a,b=iirpeak(f,q,fs=R)
    y=lfilter(a,b,rng.standard_normal(len(t)))
    return y/np.std(y)
def effect(x,ops):
    chain=fx.Pedalboard(ops)
    chain(np.ascontiguousarray(x[-R*24:].T),R,reset=True)
    return chain(np.ascontiguousarray(x.T),R,reset=False).T
room=buf(); body=buf(); glass=buf(); far=buf()
# Hushed fan, soft return air, and two narrow bands of airflow skimming the vents.
for start in range(-12,L-12,12):
    t=time(24);f=window(t,12,12)**.5
    v=rng.uniform(.79,1.16)
    layer(room,start,noise(t,64,244)*f,.042*v,rng.uniform(-.23,.23))
    for p in (-.75,.75):
        x=.84*noise(t,260,750)+.32*noise(t,940,2410)+.135*noise(t,2560,5730)
        layer(room,start,x*f,.019*v,p)
    layer(room,start,reson(t,356+rng.uniform(-10,12),27)*f,.010*v,.32)
# Transformer and rotating impeller. All modulation periods divide the loop exactly.
t=time(L);u=pi*t/L
w=pi*50*t+.27*np.sin(7*u)+.071*np.sin(69*u)
motor=np.sin(w)+.78*np.sin(2*w+.5)+.13*np.sin(4*w)+.05*np.sin(8*w)
layer(room,0,motor*(.81+.13*np.sin(5*u)+.05*np.sin(13*u)),.065,.11)
fan=np.sin(2*pi*49*t+2*np.sin(9*u)+.13*np.sin(112*u))
layer(room,0,fan*(.57+.19*np.sin(4*u)),.028,-.14)
for start,d in [(2,45),(71,72),(155,34),(221,67)]:
    t=time(d)
    f=window(t,10,13)*(.77+.1*np.sin(t*.52)+.10*np.sin(t*1.19))
    layer(room,start,(np.sin(pi*300*t+.4*np.sin(.76*t))+.24*noise(t,560,810)+.18*np.sin(pi*600*t))*f,.012,-.64)
del u,w,motor,fan

# Gradually changing pitches around the mains hum. Soft upper partials remain
# audible on small speakers. No rhythmic triggers or percussive envelopes.
def cloud(bus,start,d,hz,g,p=0,bright=False):
    t=time(d)
    a=window(t,d*rng.uniform(.31,.5),d*rng.uniform(.36,.50))
    a*=.92+.065*np.sin(t*.53+rng.uniform(0,6))+.032*np.sin(t*1.29)
    w=pi*hz*t+.49*np.sin(t*.48)+.16*np.sin(t*1.17+rng.uniform(0,6))
    s=np.sin(w)+.38*np.sin(2*w+.44)+.18*np.sin(3*w+.4*np.sin(t))
    if bright:s=.77*np.sin(w)+.16*np.sin(2*w+.43)+.08*np.sin(3*w-.21)
    grit=reson(t,hz,88 if bright else 46)
    layer(bus,start,(s+.245*grit)*a,g,p)
    for side in [-1,1]:
        v=w+side*rng.uniform(.42,1.4)*t+.7*np.sin(t*.64+side)
        layer(bus,start,(np.sin(v)+.24*np.sin(v*2-.38))*a,.36*g,.85*side)
# Pedal, minor second, fourth, and a gradual return to an open fifth.
for i,(low,mid,top) in enumerate([
    (49.8,74.8,149.6),(49.8,74.8,118.6),(44.4,66.6,112.1),
    (39.55,74.75,118.6),(49.8,74.8,132.95),(49.8,79.16,149.6),
    (37.4,74.8,111.93),(44.42,66.57,99.78),(39.55,79.1,118.6),
    (49.8,74.8,105.65),(44.4,66.55,111.93),(49.8,74.8,149.6)]):
    b=i*22
    cloud(body,b-10.4,44,low,.121,-.04)
    cloud(body,b-6,42,mid,.086,.12)
    cloud(body,b-8.5,40,top,.068,-.23)
# High, bow-like line hanging behind the wall, without a clear attack.
for b,d,n,g,p in [(-9,30,224,.033,-.45),(6,40,199.5,.043,.16),(25,30,188.3,.024,-.35),
                   (42,37,177.7,.04,.29),(63,38,158.3,.048,-.42),(80,39,199.5,.041,.47),
                   (99,30,211.35,.027,.12),(119,34,224,.035,-.18),(143,34,199.5,.037,.43),
                   (156,40,177.65,.038,-.27),(183,40,158.32,.05,.27),(207,24,149.54,.034,.31),
                   (219,37,167.9,.025,-.39),(232,43,199.5,.041,-.3)]:
    cloud(glass,b,d,n,g,p,True)
# Resonances of hollow steel tubing and glass. Two near-unison modes slide apart.
def metal(start,d,hz,p,g,bend):
    t=time(d);a=window(t,d*.39,d*.59)
    z=np.zeros(len(t))
    for ratio,amp in [(1,.86),(1.0017,.48),(1.504,.24),(2.039,.136),(3.19,.042)]:
        w=pi*hz*ratio*t+bend*(t/d)**2+.35*np.sin(.86*t+ratio)
        z+=amp*(np.sin(w)+.56*reson(t,hz*ratio,278))
    layer(glass,start,z*a,g*1.24,p)
for args in [(11,21,398.5,-.66,.014,43),(34,17,298.6,.39,.024,-67),
             (58,32,237.2,-.50,.025,76),(91,19,448.3,.62,.012,-108),
             (117,27,316.5,-.46,.02,-88),(138,32,266.2,.61,.027,42),
             (177,17,356,.6,.012,-65),(193,33,298.8,-.3,.021,153),
             (231,17,237,.45,.019,-90),(252,26,299.2,-.5,.013,71)]:
    metal(*args)
# A few muted structural sounds heard down the empty corridor.
for start,d,p,g in [(28,12,-.61,.044),(79,16,.68,.043),(149,13,-.45,.056),(225,15,.53,.052)]:
    t=time(d);q=t/d
    w=pi*(93*t+2.25*d*np.sin(np.pi*q))+.62*np.sin(4*t)
    x=.69*reson(t,91,8)+.52*noise(t,95,322)+.48*np.sin(w)+.16*np.sin(2*w)
    layer(far,start,x*window(t,d*.39,d*.55),g,p)
for start,volume,pan in [(32.6,.081,-.53),(33.41,.029,-.51),(86.2,.05,.41),(128.1,.044,.7),
                         (156.6,.070,-.43),(157.9,.038,-.31),(202.4,.039,.17),(235.3,.078,.67)]:
    t=time(5)
    x=.63*noise(t,92,355)*np.exp(-7*t)
    for hz,v in [(74.7,.7),(132.6,.49),(299,.24),(414.2,.114),(746,.08)]:
        x+=v*np.sin(pi*hz*t)*np.exp(-t*rng.uniform(1.34,3.7))
    layer(far,start,x*window(t,.095,.52),volume,pan)
# Fine, quickly damped metal stress with a slow, diffused reflection.
for s,p in [(19.4,-.38),(53.8,.65),(107.5,-.61),(171.85,.42),(240.1,-.65)]:
    for j in range(2):
        t=time(4)
        z=np.zeros(len(t))
        base=rng.choice([297.5,336.0,398.8,447.9])
        for ratio,amp in [(1,.82),(1.78,.6),(2.79,.27),(3.23,.12)]:
            z+=np.sin(pi*base*ratio*t)*amp*np.exp(-t*(1.3+ratio*.77))
        z+=noise(t,500,2300)*.64*np.exp(-13*t)
        layer(far,s+j*rng.uniform(.35,1.1),z*window(t,.032,.4),.035 if not j else .013,p)
# A short tiled-room reflection sits in front of a longer corridor return.
early=effect(room*.6+far+.29*body,[fx.HighpassFilter(107),fx.Reverb(room_size=.34,damping=.6,wet_level=.48,dry_level=0,width=.83),fx.LowpassFilter(2900)])
late=effect(far+1.41*glass+.21*body,[fx.HighpassFilter(120),fx.Reverb(room_size=.91,damping=.68,wet_level=.62,dry_level=0,width=1),fx.LowpassFilter(2140)])
mix=.77*room+body+1.79*glass+1.24*far+.46*early+.75*late
mix=effect(mix,[fx.HighpassFilter(35),fx.LowShelfFilter(86,-2.7,.73),fx.PeakFilter(260,1.5,.76)])
print('levels',*(round(float(np.std(x)),4) for x in [room,body,glass,far,early,late,mix]))
mix=np.tanh(mix*(.078/np.std(mix)))
mix=resample_poly(mix,3,1,axis=0,padtype='wrap')
print('peak',abs(mix).max(),'join step',abs(mix[-1]-mix[0]),'local rms step',np.std(np.diff(mix[:44100*5],axis=0)))
sf.write('build/render.wav',mix,44100,'FLOAT')


