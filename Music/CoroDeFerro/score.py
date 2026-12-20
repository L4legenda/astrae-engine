"""Coro de Ferro | stereo score and instruments for DawDreamer."""
import numpy as np, soundfile as sf, re, mido
from pathlib import Path
from functools import lru_cache
from scipy import signal
from chant import chant
SR=44100
BPM=90
B=60/BPM
N=round(SR*(B*160+4))
rng=np.random.default_rng(319)
def seconds(t):return np.arange(round(SR*t))/SR
def env(t,attack,hold,release):return np.clip(t/attack,0,1)*np.clip((hold+release-t)/release,0,1)
def filt(x,f,kind='highpass',order=2):return signal.sosfilt(signal.butter(order,f,kind,fs=SR,output='sos'),x,axis=0)
def hz(n):return 440*2**((n-69)/12)
tracks={n:np.zeros((N,2),'f') for n in ['Cellos','Violins','Brass','Choir','Bells','Voice','Echoes','Drums','Bass','Percussion','Atmosphere']}
midi={k:[] for k in tracks}
def event(tr,b,n,d,v):
 midi[tr].append((b,n,d,v))
def put(tr,b,x,g=1,p=0):
 k=round(b*B*SR)
 a=max(k,0);z=min(N,k+len(x))
 if a>=z:return
 mat=x[a-k:z-k]
 if mat.ndim==1:mat=mat[:,None]
 tracks[tr][a:z]+=mat*(g*np.sqrt([1-p,1+p]))
def level(x):
 r=np.sqrt(np.mean(x**2,axis=1)) if x.ndim==2 else abs(x)
 m=len(r)//2205
 return x/(.000001+np.sqrt(max(np.mean(r[:m*2205].reshape(m,2205)**2,axis=1))))
@lru_cache(None)
def sample(name):
 x,s=sf.read('instruments/'+name+'.wav',always_2d=True)
 return level(x),s
def speed(x,r):
 t=np.arange(0,len(x)-1,r)
 a=t.astype(int); frac=(t-a)[:,None]
 return x[a]*(1-frac)+x[a+1]*frac
lib={}
for f in Path('instruments').glob('*.wav'):
 m=re.match(r'(.+)-([a-g])(#?)(\d)$',f.stem)
 if not m:continue
 stem,n,sharp,o=m.groups()
 key=(int(o)+1)*12+'c d ef g a b'.index(n)+bool(sharp)
 lib.setdefault(stem,{})[key]=f.stem
@lru_cache(480)
def pitched(inst,n):
 bank=lib[inst]
 k=min(bank,key=lambda j:abs(j-n-1.2))
 x,s=sample(bank[k])
 return speed(x,s/SR*2**((n-k)/12)).astype('f')
def orch(tr,inst,b,n,d,g,p=0,attack=.006,tail=.15):
 x=pitched(inst,n)[:round(SR*(d*B+tail))]
 t=np.arange(len(x))/SR
 put(tr,b+rng.uniform(-.012,.012)-.026,x*env(t,attack,d*B,tail)[:,None],g,p)
 event(tr,b,n,d,g)
def hit(tr,name,b,g,ratio=1,p=0):
 x,s=sample(name)
 put(tr,b,speed(x,s/SR*ratio),g,p)
# Voicings from bottom to top, with a suspended ninth over the tonic.
roots=[30,26,23,25]
chords=[[42,49,54,57,61,66],[38,45,54,57,62,66],[35,47,54,59,62,66],[37,44,53,56,61,65]]
hook=[[(0,73,.60),(.75,69,.16),(1,68,.23),(1.5,66,.85),(2.75,69,.21),(3,73,.42),(3.5,76,.38)],
 [(0,78,.78),(1,76,.25),(1.5,73,.46),(2.25,69,.25),(2.75,71,.18),(3,69,.54)],
 [(0,71,.48),(.75,74,.19),(1,73,.2),(1.5,71,.95),(2.75,69,.2),(3,66,.5),(3.5,62,.33)],
 [(0,65,.55),(.75,68,.19),(1,71,.21),(1.5,73,.82),(2.5,74,.35),(3,73,.2),(3.25,71,.2),(3.5,68,.35)]]
def accent(b,n,g):
 orch('Brass','trombones-stc-rr1',b,n,.29,g,-.12)
 orch('Brass','horns-stc-rr1',b,n+12,.34,g*.78,.33)
def chorus(b,c,g,long=True):
 for j,(n,p) in enumerate(zip(c[1:],[.15,-.25,.36,-.14,.18])):
  male=n<60
  orch('Choir','chorus-male' if male else 'chorus-female',b-.08,n,3.72 if long else 1.27,g*[.92,.81,.83,.94,.72][j],p,.16 if long else .04,.43)
def motif(b,h,g,mode,stop):
 for i,(off,n,d) in enumerate(hook[h]):
  if off>=stop:continue
  vel=g*(1 if off in (0,1.5,3) else .74)
  if mode in [1,2]:
   orch('Brass','trumpets-stc-rr1',b+off,n-12,min(.39,d),vel*.95,.07)
   if d>.4:orch('Brass','trumpets-sus',b+off,n-12,d-.07,vel*.54,-.19,.045)
   if mode==2 or d>.42:orch('Brass','horns-stc-rr1',b+off,n-24,.36,vel*.84,-.24)
  if mode!=1:
   if d>.38:orch('Violins','1st-violins-sus',b+off-.06,n,d,vel*.92,-.29,.047)
   orch('Violins','1st-violins-stc-rr1',b+off,n,min(.32,d),vel*.85,.27)
  if mode==2 and d>.39:orch('Choir','chorus-female',b+off,n,d,vel*.67,.06,.028)
def strings(b,c,g,stop):
 for i,off in enumerate([0,.5,.75,1.5,2,2.5,2.75,3.5]):
  if off>=stop:break
  n=c[[0,1,2,1,0,1,2,1][i]]
  v=g*[1,.5,.8,1,.81,.47,.75,.91][i]
  orch('Cellos','celli-stc-rr'+str(1+i%2),b+off,n,.22,v,.27)
  orch('Violins','1st-violins-stc-rr'+str(2-i%2),b+off,c[[4,5,4,3,4,3,4,5][i]]+12,.24,v*.58,-.38)
def bells(b,n,g):
 hit('Bells','chimes-c5',b,g,2**((n-72)/12),-.16)
 event('Bells',b,n,1.8,g)
 t=seconds(3.2);w=t*hz(n)*2*np.pi
 x=sum(np.sin(w*r)*np.exp(-t*k)*v for r,k,v in [(1,1.45,.8),(2.008,3,.43),(3.18,6,.26),(5.42,7,.21)])
 put('Bells',b,x*np.minimum(1,t*1100),g*1.2,.27)
# Vocal cuts, with different formant shifts in the centre and sides.
tunes=[(45,44,42),(49,47,45),(45,49,50),(50,49,45),(47,47,50),(50,49,47),(49,47,44),(44,41,42),(42,42,42),(49,49,49)]
def vocal(b,i,g=.155,high=0,length=1.92,gang=False):
 n=tuple(k+high for k in tunes[i])
 for delta,det,form,pan,amp in [(0,0,.793,0,1),(.024,.12,.72,-.83,.31),(-.015,-.13,.852,.83,.32)]:
  y=chant(i,n,B*length,form,det)
  y=level(np.tanh(filt(y,101)*3.1))
  put('Voice',b+delta-.088,y,g*amp,pan)
  if delta==0:
   for off,a,p in [(.75,.149,-.7),(1.5,.095,.72),(2.25,.058,-.56)]:
    put('Echoes',b+off-.085,filt(y,3500,'lowpass'),g*a,p)
 if gang:
  x=chant(i,tuple(k+12 for k in n),B*length,.936,.04)
  put('Echoes',b-.05,level(x),g*.44,.2)
def kick(b,v):
 t=seconds(.515)
 phase=2*np.pi*(44*t+84*.042*(1-np.exp(-t/.042))+164*.009*(1-np.exp(-t/.009)))
 body=np.sin(phase)*np.exp(-t*6.8)+.17*rng.normal(size=len(t))*np.exp(-t*230)
 y=np.tanh(body*2.65)*env(t,.0008,.31,.2)
 put('Drums',b,y,.94*v)
 event('Drums',b,36,.25,v*.1)
def clap(b,v):
 t=seconds(.32);r=rng.normal(size=len(t))
 envelope=sum(np.exp(-np.maximum(t-off,0)*d)*(t>=off) for off,d in [(0,165),(.009,190),(.02,125),(.031,26)])
 y=filt(r, [820,9900],'bandpass')*envelope
 put('Drums',b-.023,np.tanh(y*1.7)*env(t,.001,.2,.1),v*.36)
 hit('Percussion','snare-rh-ff',b,.093*v,.79,.16)
 event('Drums',b,39,.2,.1*v)
def hat(b,v,d):
 t=seconds(d*6)
 x=filt(rng.normal(size=len(t)),7000)
 put('Percussion',b,x*np.exp(-t/d)*v,rng.uniform(-.6,.6))
 event('Drums',b,42,.1,v)
def sub(b,n,d,v,slide=0):
 t=seconds(d*B);f0=hz(n)
 f=f0*2**((slide*np.clip((t-t[-1]+.195)/.155,0,1)+4.2*np.exp(-t*36))/12)
 phase=np.cumsum(2*np.pi*f/SR)
 x=np.sin(phase)+.25*np.sin(phase*2-.4)+.145*np.sin(phase*3+.22)
 y=np.tanh(1.62*x)*(1-.25*t/t[-1])*env(t,.044,t[-1]-.042,.042)
 put('Bass',b,y,.52*v)
 event('Bass',b,n,d,.1*v)
def beat(b,h,pattern,stop):
 n=roots[h]
 if pattern==0: seq=[(0,1.35), (1.5,.66),(2.75,.8)]
 if pattern==1: seq=[(0,.58),(.75,.59),(1.5,1.08),(2.75,.55),(3.5,.43)]
 if pattern==2: seq=[(0,1.24),(1.5,.62),(2.25,.38),(2.75,.6),(3.5,.46)]
 if pattern==3: seq=[(0,1.36),(1.5,1),(2.75,1.15)]
 for i,(off,d) in enumerate(seq):
  if off>=stop:break
  v=[1,.87,.91,.84,.77][i]
  kick(b+off,v)
  sub(b+off,n+(12 if h==2 and i==1 else 0),min(d,stop-off),1,(roots[(h+1)%4]-n) if off+d>=3.83 else 0)
 if pattern:
  for off in [1,3]:
   if off<stop:clap(b+off+.015,1 if pattern!=3 else .77)
  for i,off in enumerate([.25,.5,1.25,1.75,2,2.5,3.25,3.75]):
   if off>=stop or pattern==3 and i%2==0:continue
   hat(b+off+.012*(i%2),[.048,.098,.07,.052,.046,.096,.06,.08][i],.072 if i in [1,5] else .022)
  for off in [.75,2.25,2.75,3.75]:
   if off<stop:hit('Percussion','conga-opn-rr1',b+off,.057 if off!=2.75 else .08,.73 if off==.75 else .96,-.24)
  if h in [1,3] and stop==4:
   for j in range(4):hat(b+3.5+j/8,.064+.016*j,.024)
def sweep(end,beats):
 t=seconds(beats*B);r=t/t[-1]
 y=filt(rng.normal(size=(len(t),2)),[450,9200],'bandpass')
 put('Atmosphere',end-beats,y*(r**3*np.minimum(1,(1-r)*70))[:,None],.118)
 hit('Atmosphere','cymbal_roll-a-f',end-beats,.029,8.1/(beats*B))
def impact(b):
 hit('Atmosphere','bass_drum-f',b,.18,.76)
 t=seconds(3.3)
 x=filt(rng.normal(size=(len(t),2)),[220,11200],'bandpass')*np.exp(-2.3*t[:,None])
 put('Atmosphere',b,x,.14)
def score():
 for bar in range(40):
  h=bar%4;b=bar*4;c=chords[h]
  end={3:3.5,7:2.75,15:3,23:3,31:3.5,35:3}.get(bar,4)
  if bar in (0,4,8,16,20,24,32,36,39):impact(b)
  if bar in (0,4,16,18,20,24,32,36):bells(b,c[4]+12,.067)
  if bar<4 or 20<=bar<24:
   strings(b,c,[.055,.077,.087,.096][h],end)
   chorus(b,c,.052 if bar<4 else .072)
   orch('Cellos','celli-sus',b,c[0],3.5,.093)
   motif(b,h,.058 if bar<4 else .073,0,end)
   if h>=2:
    for o in [0,1.5,2.75]:accent(b+o,c[0],.074)
   if bar>=20:
    kick(b,.68);sub(b,roots[h],1.58,.84)
    vocal(b+1.5,2*h+1,.105,12,2.31,False)
  elif bar<16 or 24<=bar<36:
   sparse=bar<8 or bar>=32
   beat(b,h,0 if sparse else (3 if bar in [12,13] else 1+bar%2),end)
   for o in ([0,2.75] if sparse else [0,.75,1.5,2.75]):
    if o<end:accent(b+o,c[0],.102 if o==0 else .076)
   if sparse:
    chorus(b,c,.053,bar>=32)
    if bar>=32:strings(b,c,.062,end)
   else:
    motif(b,h,.088 if bar<24 else .092,1 if bar<24 else 2,end)
    if bar>=24 or bar>=12:chorus(b,c,.041)
    if bar>=28 or bar in (14,15):strings(b,c,.067,end)
   if 28<=bar<32:
    vocal(b,2*h,.134,0,1.89,True)
    vocal(b+2,2*h+1,.119,12,1.86)
   elif 12<=bar<16:
    vocal(b,2*h,.135,0,1.85,True)
    if h in [0,2]:vocal(b+2.5,8,.144,0,.86)
   else:
    vocal(b,2*h,.15,0,1.88,bar>=24)
    vocal(b+2,2*h+1,.15,0,1.97,bar>=24 or bar<8)
  else:
   if bar==39:c=chords[0]
   chorus(b,c,.086)
   orch('Cellos','celli-sus',b,c[0],3.73,.074)
   if bar<20:
    for o,n,d in hook[h][:4]:
     orch('Choir','chorus-female',b+o,n,d+.11,.076,.1,.075,.23)
    if h in (1,3):vocal(b+.5,h,.079,12,2.82)
   else:
    if bar<39:
     motif(b,h,.061,0,4)
     vocal(b,2*h,.116,0,2.68,True)
    else:
     accent(b,42,.117);bells(b,66,.085);sub(b,30,2.5,.84)
     vocal(b,3,.162,-3,3.36,True)
 for b in [15.4,30.75,63,95,127.5,143]:sweep(b,5)
 for b in (15,31,95,127):
  vocal(b+.24,9,.126,0,.69)
 for b in [30,94,126]:
  for j in range(6):hit('Percussion','snare-rh-ff',b-1+j*.25,.029+.012*j,.68+j*.086,-.17)
def write_midi():
 mid=mido.MidiFile(ticks_per_beat=480)
 for idx,(tr,evs) in enumerate(midi.items()):
  if not evs:continue
  mt=mido.MidiTrack();mid.tracks.append(mt);mt.name=tr
  mt.append(mido.MetaMessage('set_tempo',tempo=mido.bpm2tempo(BPM)))
  ch=9 if tr=='Drums' else idx
  mt.append(mido.Message('program_change',channel=ch,program={'Cellos':42,'Violins':48,'Choir':52,'Brass':61,'Bells':14,'Bass':38}.get(tr,0)))
  events=[]
  for b,n,d,v in evs:
   events.extend([(b,1,n,int(min(127,1050*v))),(b+d,0,n,0)])
  prev=0
  for beat,on,n,v in sorted(events):
   k=max(0,round(480*beat))
   mt.append(mido.Message('note_on' if on else 'note_off',note=n,channel=ch,velocity=v,time=k-prev));prev=k
 mid.save('Coro de Ferro.mid')
if __name__=='__main__':
 score();write_midi()
 for name,x in tracks.items():
  print(name,round(float(np.max(abs(x))),3),round(float(np.std(x)),3))
  sf.write('build/'+name+'.wav',x,SR,'FLOAT')
