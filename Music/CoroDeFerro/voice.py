from pathlib import Path
import numpy as np, soundfile as sf, pyworld as pw
lines=['Ferro na brasa!', 'Fogo no chão!', 'Bate mais forte!', 'Meu coração!', 'Gira, gira!', 'Deixa queimar!', 'Toda cidade!', 'Vai acordar!', 'Bate!', 'Vai!']
def prepare():
 from piper_tts import PiperVoice,SynthesisConfig
 p=PiperVoice.load('instruments/voice.onnx')
 for i,line in enumerate(lines):
  dest=f'instruments/word{i}.wav'
  if not Path(dest).exists():
   c=next(p.synthesize(line,SynthesisConfig(length_scale=1.12)))
   sf.write(dest,c.audio_float_array,c.sample_rate)
  x,s=sf.read(dest)
  f,t=pw.dio(x,s,frame_period=5)
  print(i,line,round(len(x)/s,3),np.median(f[f>0]))
  for k in range(0,len(x),s//2):
   print( round(k/s,2), ' '.join('%02d'%min(99,int(np.std(x[j:j+550])*500)) for j in range(k,min(k+s//2,len(x)),s//40)))
if __name__=='__main__':prepare()
