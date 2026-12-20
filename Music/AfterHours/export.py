from pathlib import Path
import subprocess,struct,numpy as np,soundfile as sf
name='After Hours'
credit='Original ambient composition. All sound sources synthesized.'
x,s=sf.read('build/render.wav',dtype='float32')
assert len(x)==264*s
for ext,codec in [('wav',['-c:a','pcm_s24le']),('mp3',['-c:a','libmp3lame','-b:a','256k']),('ogg',['-c:a','libvorbis','-q:a','7'])]:
 f=Path(name+'.'+ext)
 subprocess.run(['ffmpeg','-y','-v','error','-i','build/render.wav','-metadata','title=После приёма','-metadata','comment='+credit,'-metadata','LOOPSTART=0','-metadata','LOOPEND='+str(len(x)),*codec,str(f)],check=True)
 if ext=='wav':
  # RIFF smpl uses an inclusive end, Vorbis LOOPEND is exclusive.
  with f.open('r+b') as h:
   h.seek(0,2)
   h.write(struct.pack('<4s16I',b'smpl',60,0,0,round(1e9/s),60,0,0,0,1,0,0,0,0,len(x)-1,0,0))
   length=h.tell()-8
   h.seek(4);h.write(struct.pack('<I',length))
 y,sr=sf.read(f,dtype='float32')
 print(ext,sr,len(y),abs(y[-1]-y[0]),'peak',np.abs(y).max())
 assert sr==s and len(y)==len(x)



