"""Soft Light. One continuous circuit, 48 bars, 60 BPM, D major."""
import numpy as np, soundfile as sf, pedalboard as fx, subprocess
from scipy.signal import butter, sosfilt
from functools import lru_cache
from piano import key
from pathlib import Path
S=44100
N=192*S
r=np.random.default_rng(2475)
def buf(): return np.zeros((N,2),dtype='f')
keys=buf()
air=buf()
def put(bus,x,t,gain,pan=0):
 i=round(t*S)%N
 x=x*(gain*np.sqrt([1-pan,1+pan]))
 n=min(len(x),N-i)
 bus[i:i+n]+=x[:n]
 if n<len(x):bus[:len(x)-n]+=x[n:]
def curve(t):
 return .5-.5*np.cos(np.pi*np.clip(t,0,1))
@lru_cache(96)
def sampled(n,v):
 root=round(n/3)*3
 x,s=sf.read('build/'+key(root,v),dtype='float32')
 ix=np.arange(0,min(11*s,len(x)-1),2**((n-root)/12))
 y=np.stack([np.interp(ix,np.arange(len(x)),ch) for ch in x.T],axis=1)
 y/=np.sqrt(np.mean(y[2100:16758]**2))
 return y.astype('f')
def piano(t,n,g,d,v=1):
 x=sampled(n,v)[:int((d+1.15)*S)]
 u=np.arange(len(x))/S
 e=curve(u/.035)*curve((u[-1]-u)/1.15)
 put(keys,x*e[:,None],t+r.normal(0,.021),g*r.uniform(.94,1.05),np.clip((n-61)*.008,-.18,.18))
@lru_cache(None)
def cushion(n):
 # Very slow beating between a pair of soft, slightly detuned voices.
 t=np.arange(12*S)/S
 f=440*2**((n-69)/12)
 y=[]
 for j in (-1,1):
  w=2*np.pi*(f*t+j*.11*t+.067*np.sin(t*1.48+j))
  y.append(.79*np.sin(w)+.18*np.sin(2*w+.19)+.085*np.sin(3*w)+.31*np.sin(w-j*1.45*t+.32))
 return np.array(y,dtype='f').T
def pad(t,n,g):
 x=cushion(n)
 u=np.arange(len(x))/S
 e=curve(u/4.3)*curve((12-u)/4.2)
 put(air,x*e[:,None],t-2.05+r.uniform(-.32,.32),g,r.uniform(-.33,.33))
def flute(t,n,g,d):
 u=np.arange(round(S*(d+1.5)))/S
 w=2*np.pi*440*2**((n-69)/12)*u+.064*np.sin(2*np.pi*4.24*u)*curve(u/2)
 a=curve(u/1.22)*curve((u[-1]-u)/1.48)
 z=np.sin(w)+.147*np.sin(2*w-.33)+.062*np.sin(3*w)
 put(air,np.stack([z,np.sin(w-.36)+.15*np.sin(2*w)+.068*np.sin(3*w)],1)*a[:,None],t-.66,g,.19)
# bass, left hand, two inner voices and the colour note
G=[43,50,59,62,69]; Df=[42,50,57,64,66]; E=[40,47,55,62,66]
D=[38,45,54,61,64]; Bm=[47,54,57,62,66]; A=[45,52,59,62,64]
G6=[43,50,55,59,64]; Fs=[42,49,57,61,64]; A9=[45,52,57,61,71]
D6=[38,45,54,59,64]
form=[G,Df,E,D6, Bm,A,G6,Df, E,G6,D,A9, G,Fs,Bm,E, G,Df,A,Bm, G6,Df,E,A]
# Melodic phrases continue over the 8-second boundaries.
lines=[
 [(1.46,71),(2.97,69),(4.12,66),(6.46,62)],
 [(1,64),(2.44,66),(5.02,69)],
 [(.55,67),(3.05,66),(4.46,64),(6.1,59)],
 [(1.45,62),(2.98,64),(3.97,66)],
 [(1,69),(2.52,73),(3.95,74),(6.5,71)],
 [(.98,69),(2.58,64),(4.48,62),(6.96,64)],
 [(1.5,67),(3.02,71),(4.5,69)],
 [(.55,66),(3.06,64),(4.53,62)],
 [(2.5,59),(4,62),(5,66),(6.48,67)],
 [(1.48,64),(4.01,62),(6.92,59)],
 [(1,61),(2.49,62),(3.97,66),(6.57,69)],
 [(.47,71),(2,69),(5.02,64)],
 [(1.44,71),(3.06,69),(4.09,66),(5.96,62),(7.44,64)],
 [(1,66),(2.54,69),(4.95,73)],
 [(.49,74),(2.51,73),(4.03,71),(6.54,69)],
 [(.96,67),(3.5,66),(4.96,64)],
 [(1.04,62),(2.43,67),(4.0,71),(6.47,69)],
 [(1,66),(3.55,64),(5,62),(6.53,57)],
 [(1.5,59),(3.03,62),(5.03,64)],
 [(1,66),(2.52,69),(4.55,71)],
 [(1.53,67),(3,64),(5.06,62)],
 [(1,57),(2.47,62),(4.03,66),(6.97,64)],
 [(1.48,62),(3,59),(4.48,64),(6.45,66)],
 [(1.04,64),(3.08,62),(4.59,59),(6.43,64)]]
for i,c in enumerate(form):
 b=i*8
 dyn=1+.076*np.sin(i*np.pi/6-.9)
 for n,g in zip(c,[.24,.185,.241,.196,.134]):pad(b,n,g*dyn)
 piano(b+.08,c[0],.37,5.87)
 piano(b+[.91,.56,1.03,1.49][i%4],c[1],.265,4.72)
 piano(b+[2.52,1.52,2.08,2.57][i%4],c[2],.201,4.24)
 if i%3!=1:piano(b+4.51,c[1],.18,2.94)
 piano(b+5.53,c[3] if i%3 else c[2],.182,2.28)
 for j,(off,n) in enumerate(lines[i]):
  dur=lines[i][j+1][0]-off+.54 if j+1<len(lines[i]) else 3.03
  g=([.53,.436,.491,.39,.327][j])*dyn*(.80 if n>=71 else 1)
  piano(b+off,n,g,dur,3 if (i+j)%4==0 or (i in [4,12,16] and j==0) else 1)
for t,n,g,d in [(26,69,.113,4),(31,66,.14,5),(39,64,.16,5),(45,62,.145,4),
 (70,59,.132,5),(76,62,.156,4),(82,64,.16,4),(87,69,.152,4),(92,64,.14,4),
 (121,67,.124,5),(127,66,.127,3),(130,62,.152,4),(135,64,.12,4),(142,66,.128,3),
 (149,64,.143,4),(153,62,.144,4),(159,59,.134,4),(183,62,.108,5),(189,69,.104,5)]:
 flute(t,n,g,d)
def circular_fx(x,ops):
 # Fill delay lines with the previous cycle's final 16 seconds, then process the whole loop.
 chain=fx.Pedalboard(ops)
 chain(np.ascontiguousarray(x[-S*16:].T),S,reset=True)
 return chain(np.ascontiguousarray(x.T),S,reset=False).T
keys=circular_fx(keys,[fx.HighpassFilter(66),fx.LowShelfFilter(213,-2.9,.7),fx.HighShelfFilter(1550,-4.3,.65),fx.LowpassFilter(4750)])
air=circular_fx(air,[fx.HighpassFilter(76),fx.LowpassFilter(1700)])
room=circular_fx(keys+.42*air,[fx.HighpassFilter(170),fx.Reverb(room_size=.825,damping=.61,wet_level=.69,dry_level=0,width=.93),fx.LowpassFilter(3450)])
mix=keys+.82*air+.41*room
mix*=.074/np.std(mix)
mix=np.tanh(mix)
print('Source RMS',np.std(keys),np.std(air),np.std(room),'peak',np.max(np.abs(mix)))
sf.write('build/render.wav',mix,S,'FLOAT')
print('boundary',mix[-1],mix[0],'step',abs(mix[0]-mix[-1]),'normal rms step',np.std(np.diff(mix[:S*4],axis=0)))

