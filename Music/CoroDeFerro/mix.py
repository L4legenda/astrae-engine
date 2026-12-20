"""Coro de Ferro. Run score.py and overdub.py to regenerate sources, then mix.py for the multitrack bounce."""
from pathlib import Path
import dawdreamer as daw, numpy as np,soundfile as sf,subprocess
import pedalboard as fx
import sys
instrumental = '--instrumental' in sys.argv
title = 'Coro de Ferro' + (' (Instrumental)' if instrumental else '')

S=44100
engine=daw.RenderEngine(S,512)
engine.set_bpm(90)
# gain | low cut | room send | sidechain depth
settings={
 'Ferro':(1.23,191,.25,.11),'Cellos':(1.36,63,.25,.29),'Violins':(1.41,190,.33,.23),'Brass':(1.63,97,.21,.22),
 'Choir':(1.27,144,.36,.29),'Bells':(.91,275,.40,.31),'Voice':(1.42,81,.17,.09),
 'Echoes':(1.2,173,.49,.12),'Drums':(.76,25,.029,0),'Bass':(.84,27,0,.64),
 'Percussion':(1.12,154,.2,0),'Atmosphere':(.90,42,.28,0)}
out=Path('Stems');out.mkdir(exist_ok=True)
def read(name):return sf.read('build/dub-'+name+'.wav',dtype='float32')[0].T.copy()
drums=read('Drums')
N=drums.shape[1]
duck=np.zeros(N,'f')
for k in np.arange(0,160,.25):
 i=round(k*S*2/3)
 if np.max(abs(drums[0,i:i+1200]))<.75:continue
 r=np.arange(int(S*.28))
 duck[i:i+len(r)]=np.maximum(duck[i:i+len(r)],np.interp(r/S,[0,.035,.10,.17,.28],[.85,1,.65,.19,0]))
room=np.zeros_like(drums)
graph=[]
names=[]
def channel(name,x):
 x[:,-2*S:]*=np.linspace(1,0,2*S,dtype='f')
 if not instrumental: sf.write(out/(name+'.wav'),x.T*.50,S,'PCM_24')
 node=engine.make_playback_processor(name,x)
 names.append(name)
 graph.append((node,[]))
for name,(gain,cut,send,depth) in settings.items():
 if instrumental and name in ('Voice','Echoes'):continue
 x=read(name)
 plugins=[fx.HighpassFilter(cutoff_frequency_hz=cut)]
 if name=='Voice':plugins.extend([fx.PeakFilter(1350,4.4,.75),fx.HighShelfFilter(5000,2,.75)])
 if name=='Brass':plugins.extend([fx.PeakFilter(1900,-1.8,.7),fx.HighShelfFilter(7300,-2,.7)])
 if name=='Bass':plugins=[fx.HighpassFilter(cutoff_frequency_hz=18)]
 if name in ('Cellos','Choir','Violins','Voice','Echoes'):plugins.append(fx.Compressor(threshold_db=-16,ratio=2.1,attack_ms=24,release_ms=120))
 x=fx.Pedalboard(plugins)(x,S)
 x*=gain
 if name=='Bass':x=np.tanh(x*1.39)*.89
 if name=='Voice':x=np.tanh(x*1.34)*.91
 if name=='Brass':x=np.tanh(x*1.88)*.67
 room+=x*send
 x*=1-duck*depth
 channel(name,x)
wet=fx.Pedalboard([fx.HighpassFilter(230),fx.Reverb(room_size=.84,damping=.42,width=1,wet_level=.79,dry_level=0),fx.LowpassFilter(6600)])(room,S)
channel('Hall',wet*(1-.27*duck))
bus=engine.make_add_processor('Stereo',[1.]*len(names))
glue=engine.make_compressor_processor('Glue',threshold=-4,ratio=1.72,attack=24,release=117)
graph.extend([(bus,names),(glue,['Stereo'])])
engine.load_graph(graph)
engine.render(N/S)
y=engine.get_audio()
print('Raw peak and RMS',np.max(abs(y)),np.std(y))
y=fx.Pedalboard([fx.HighpassFilter(21),fx.LowShelfFilter(103,-1.25,.7),fx.HighShelfFilter(610,2.3,.67),fx.HighShelfFilter(5300,.5,.8)])(y,S)
y=np.tanh(y*1.52)*.916*10**(-1.6/20)
y[:,-S:]*=np.linspace(1,0,S)
sf.write(title+'.wav',y.T,S,'PCM_24')
subprocess.run(['ffmpeg','-y','-loglevel','error','-i',title+'.wav','-metadata','title='+title,'-b:a','320k',title+'.mp3'],check=True)
if not instrumental:Path('Coro de Ferro.lof').write_text(''.join('file "Stems/'+name+'.wav"\n' for name in names))
print('Master peak and RMS',np.max(abs(y)),np.std(y))



