import numpy as np, soundfile as sf,pyworld as pw
from scipy.ndimage import gaussian_filter1d
from functools import lru_cache
@lru_cache(None)
def speech(i):
 x,s=sf.read(f'instruments/word{i}.wav')
 f,t=pw.dio(x,s,f0_floor=64,frame_period=5)
 f=pw.stonemask(x,f,t,s)
 return s,t,f,pw.cheaptrick(x,f,t,s),pw.d4c(x,f,t,s)
bounds=[(.22,.56, .63, .66,.86,1.15),(.208,.46,.54,.62,.79,1.045),(.24,.40,.50,.70,.99,1.24),(.245,.46,.58,.685,.80,1.09),(.213,.413,.55,.59,.73,.93),(.215,.40,.515,.63,.69,1.055),(.221,.366,.42,.55,.84,1.09),(.195,.37,.42,.595,.66,.95),(.215,.40,.49,.52,.56,.695),(.19,.30,.36,.393,.43,.59)]
@lru_cache(None)
def chant(i,notes,length,shift=.79,detune=0.):
 s,t,f,sp,ap=speech(i)
 # Map the syllable attacks to the sixteenth-note grid, retaining the consonants.
 dest=np.array([0,.255,.405,.53,.78,1.])
 if i in (1,3,5,7):dest=np.array([0,.22,.355,.477,.62,1.])
 if i in (4,8,9):dest=np.array([0,.28,.48,.54,.76,1.])
 newt=np.arange(0,length*shift,.005)
 u=newt/(length*shift)
 j=np.interp(u,dest,bounds[i])/.005
 a=np.floor(j).astype(int)
 def warp(y):
  b=(j-a)[:,None]
  return (1-b)*y[a]+b*y[a+1]
 f0=f[np.rint(j).astype(int)]
 tone=np.interp(u,[0,.055,.14,.23,.32,.45,.53,.582,.77,.9,1.],
    [notes[0]-2,notes[0]+.45,notes[0],notes[0]-.15,notes[1],notes[1],notes[2]-.8,notes[2]+.33,notes[2],notes[2]-.3,notes[2]-2.8])
 tone+=.15*np.sin(u*length*32)+detune
 hz=440*2**((tone-69)/12)/shift
 hz*=np.where(f0>0,(np.maximum(f0,1)/135)**.15,0)
 x=pw.synthesize(hz,warp(sp),warp(ap),s,frame_period=5)
 x=np.interp(np.arange(round(length*44100))*shift*s/44100,np.arange(len(x)),x)
 return x*np.minimum(1,np.arange(len(x))/550)*np.minimum(1,np.arange(len(x))[::-1]/1600)
if __name__=='__main__':
 y=np.concatenate([chant(i,n,1.32) for i,n in enumerate([(42,45,49),(49,47,45),(45,49,50),(50,49,45),(47,47,50),(50,49,47),(49,47,44),(44,41,42)])])
 sf.write('build/check.wav',np.tanh(y*1.7),44100)
