"""Матовое стекло • a circular miniature in D minor with Dorian inflections."""
from pathlib import Path
from functools import lru_cache
import numpy as np, soundfile as sf, pedalboard as fx
from scipy.signal import resample_poly, butter, sosfilt
from piano import key
S=44100
R=S//3
length=216
rng=np.random.default_rng(22073)
keys=np.zeros((length*S,2),np.float32)
mist=np.zeros((length*R,2),np.float32)
def place(bus,t,sound,vol,pan=0):
    a=round(t*len(bus)/length)%len(bus)
    n=min(len(bus)-a,len(sound))
    x=sound*(vol*np.sqrt([1-pan,1+pan])).astype('f')
    bus[a:a+n]+=x[:n]
    if n<len(x):bus[:len(x)-n]+=x[n:]
def ease(t):return .5-.5*np.cos(np.pi*np.clip(t,0,1))
def env(t,a,b):return ease(t/a)*ease((t[-1]-t)/b)
def freq(n):return 440*2**((n-69)/12)
@lru_cache(None)
def felt(n):
    # Play a slightly higher string slowly for a darker tone.
    base=min(81,round((n+2)/3)*3)
    filename=key(base,1)
    path=Path('../SoftLight/build')/filename
    if not path.exists():path=Path('build')/filename
    x,s=sf.read(path,dtype='float32')
    p=np.arange(0,min(len(x)-1,9*s),s/S*2**((n-base)/12))
    j=p.astype(int)
    frac=(p-j).astype('f')[:,None]
    y=x[j]+frac*(x[j+1]-x[j])
    return y/np.sqrt(np.mean(y[2300:16300]**2))
def note(t,n,g,d=4.8,shadow=False):
    x=felt(n)[:round((d+1.6)*S)]
    u=np.arange(len(x))/S
    y=x*env(u,.062 if n<66 else .085,1.6).astype('f')[:,None]
    place(keys,t+rng.normal(0,.029),y,g,(n-59)*.009)
    if shadow:
        # Only the middle of the reversed resonance swells into the note.
        a=x[round(.28*S):round(5.2*S)][::-1]
        w=env(np.arange(len(a))/S,3.95,.75)
        place(keys,t+.16-len(a)/S,a*w[:,None],g*.36,-.43)
@lru_cache(None)
def bow(n):
    t=np.arange(15*R)/R
    y=[]
    for p in (-1,1):
        f=freq(n)
        w=2*np.pi*(f*t+p*.044*t+.053*np.sin(1.47*t+p)+.044*np.sin(.57*t))
        z=np.sin(w)+.35*np.sin(w*2+.24)+.13*np.sin(w*3-.71)+.063*np.sin(w*4+.27)
        z+=.43*np.sin(w-p*1.31*t+.61)+.062*np.sin(5*w+p*.4*t)
        y.append(z*(.90+.1*np.sin(.77*t+p)))
    return (np.array(y).T*env(t,6,6)[:,None]).astype('f')
def halo(t,n,vol,d):
    u=np.arange(round(d*R))/R
    w=2*np.pi*freq(n)*u
    a=env(u,.47*d,.50*d)
    # A thin upper resonance, with left and right beating at different rates.
    x=np.stack([np.sin(w+q*.33*u)+.38*np.sin(w-q*.76*u+.31)+.075*np.sin(w*2.002) for q in (-1,1)],1)
    place(mist,t,x*a[:,None],vol,.21)
D=(38,45,53,64);Dm=(38,45,53,60);B=(34,41,50,57);G=(43,50,57,58)
A=(33,45,52,62);F=(41,48,57,64);C=(36,43,52,62);G6=(43,50,59,64)
DA=(33,45,53,62);Bs=(34,41,52,62);Cs=(36,43,53,62)
changes=[D,Dm,B,DA, G,F,C,A, D,F,G6,G, B,Bs,DA,A, G,Dm,C,F, B,C,DA,A]
phrases=[
 [(1.4,65),(3.68,64),(6.9,57)],
 [(3.62,60),(5.91,62)],
 [(1.16,69),(4.52,65),(6.82,64)],
 [(1.04,62),(5.79,57)],
 [(2.35,58),(4.6,62),(7.88,65)],
 [(2.2,64),(5.53,60)],
 [(1.27,55),(4.61,60),(6.7,62)],
 [(3.31,64),(5.6,61)],
 [(1.21,62),(3.56,69),(6.9,65)],
 [(1.09,64),(5.65,60)],
 [(2.37,62),(4.52,64),(7.76,59)],
 [(2.28,58),(5.68,57)],
 [(1.25,65),(3.5,69),(6.64,72)],
 [(2.39,69),(5.62,64)],
 [(1.15,65),(3.4,64),(6.69,62)],
 [(1.12,57),(5.67,61)],
 [(1.27,62),(4.54,65),(7.77,67)],
 [(2.29,65),(4.58,60),(6.89,57)],
 [(3.35,55),(6.78,62)],
 [(1.04,64),(5.57,65)],
 [(1.16,62),(4.51,57),(6.8,53)],
 [(2.18,55),(5.59,60)],
 [(1.30,62),(4.56,57)],
 [(2.24,64),(6.84,57)]]
for i,(ch,phrase) in enumerate(zip(changes,phrases)):
    b=9*i
    for j,(n,g) in enumerate(zip(ch,[.13,.157,.133,.082])):
        place(mist,b-3+rng.uniform(-.57,.57),bow(n),g*rng.uniform(.94,1.06),[-.06,.1,-.25,.24][j])
    note(b+.07,ch[0] if ch[0]>=38 else ch[0]+12,.188,6.51)
    if i%3!=1:note(b+3.41,ch[1] if ch[1]>=46 else ch[1]+12,.116,4.75)
    for j,(off,n) in enumerate(phrase):
        dur=phrase[j+1][0]-off+1 if j<len(phrase)-1 else 4.27
        note(b+off,n,[.325,.25,.218][j]*rng.uniform(.94,1.06)*(.72 if n>67 else 1),dur,j==0 and i in (0,4,7,9,12,14,17,21,23))
# A submerged, slowly drifting line connects the spaces between the piano phrases.
for onset,n,g,d in [(-5,69,.047,18),(12,65,.055,18),(26,64,.053,13),(35,62,.057,17),
 (47,67,.036,11),(56,64,.054,18),(69,69,.048,16),(81,72,.036,14),(95,71,.024,8),
 (99,70,.035,13),(108,69,.053,17),(119,64,.055,15),(130,65,.039,9),
 (135,64,.047,11),(143,62,.045,17),(155,60,.055,17),(170,64,.048,15),
 (182,65,.042,11),(191,62,.051,15),(201,64,.044,15)]:
    halo(onset,n,g,d)
# A quiet, slowly opening noise band like air moving in a room.
for i in range(12):
    u=np.arange(R*35)/R
    f=rng.uniform(430,830)
    x=sosfilt(butter(2,[f*.62,f*1.64],fs=R,btype='bandpass',output='sos'),rng.normal(size=(len(u),2)),axis=0)
    place(mist,i*18-9,x*env(u,17,17)[:,None],.022,rng.uniform(-.44,.44))
def process(x,ops):
    board=fx.Pedalboard(ops)
    board(np.ascontiguousarray(x[-S*20:].T),S,reset=True)
    return board(np.ascontiguousarray(x.T),S,reset=False).T
keys=process(keys,[fx.HighpassFilter(75),fx.LowShelfFilter(217,-2.2,.8),fx.HighShelfFilter(1300,-3,.8),fx.LowpassFilter(3700)])
bed=resample_poly(mist,3,1,axis=0,padtype='wrap')
bed=process(bed,[fx.HighpassFilter(57),fx.LowShelfFilter(158,-2.4,.8),fx.LowpassFilter(1890)])
wet=process(keys+.52*bed,[fx.HighpassFilter(190),fx.Reverb(room_size=.87,damping=.62,wet_level=.66,dry_level=0,width=.91),fx.LowpassFilter(3100)])
print('RMS',*(float(np.std(x)) for x in [keys,bed,wet]))
mix=keys+bed+.54*wet
mix*=.068/np.std(mix)
mix=np.tanh(mix)
print('Peak',abs(mix).max(),'boundary',mix[-1]-mix[0],'RMS step',np.std(np.diff(mix[:4*S],axis=0)))
sf.write('build/render.wav',mix,S,'FLOAT')

