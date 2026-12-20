"""Second pass. Doubled hook, solo breaks, drum transients and drop edits."""
from score import *
def horn(n,b,d,g):
 t=seconds(B*d+.092)
 y=np.zeros((len(t),2))
 for j,cents in enumerate([-.094,.063,0]):
  fr=hz(n-12)*2**((cents+.46*np.exp(-t*38)+.049*np.sin(35*t))/12)
  w=np.cumsum(fr*2*np.pi/SR)
  a=(np.sin(w)+.63*np.sin(2*w+.15)+.49*np.sin(w*3)+.32*np.sin(4*w+.3)+.14*np.sin(w*6))
  # Metallic overtone with a fast pitch fall
  a+=np.exp(-12*t)*(.55*np.sin(3.021*w)+.31*np.sin(4.61*w))
  y+=a[:,None]*np.array([[.55,.11],[.11,.55],[.58,.58]][j])
 x=np.tanh(y*.94)*((.64+.48*np.exp(-9*t))*env(t,.009,B*d,.09))[:,None]
 put('Ferro',b,x,g)
 for j in (1,2):
  put('Ferro',b+.75*j,filt(x,2900,'lowpass'),g*(.2**j),(-1)**j*.65)
 orch('Ferro','trumpets-stc-rr1',b,n,min(.3,d),g*.76,-.15)
 if d>.35:orch('Ferro','trumpets-sus',b+.015,n,d-.06,g*.57,.34,.041)
def cut(x,beat,end,depth=1):
 l,r=int(beat*B*SR),int(end*B*SR)
 t=np.arange(r-l)
 x[l:r]*=1-depth*np.clip(np.minimum(t,r-l-t)/1200,0,1)[:,None]
tracks['Ferro']=np.zeros((N,2),'f')
midi['Ferro']=[]
for bar in [*range(8,16),*range(24,32)]:
 h=bar%4
 for off,n,d in hook[h]:
  if (bar==15 and off>=3) or (bar==31 and off>=3.4):continue
  horn(n,bar*4+off,d,.113*(1 if d>.3 else .84)*(1 if bar>=24 else .92))
for bar in (5,7,33,35):
 for off,n,d in hook[bar%4][:4]:horn(n,bar*4+off,d,.066)
for bar in (9,11,25,27):
 # Answering calls up an octave
 b=bar*4
 vocal(b+2,2*(bar%4)+1,.142,12,1.84,False)
for bar in [12,14,33,35]:
 for j in range(2):vocal(bar*4+2+j*.75,8 if bar!=35 else 9,.128,0 if j==0 else 12,.693)
for bar in (32,34):
 vocal(bar*4+2.5,2*(bar%4)+1,.133,12,1.425)
for tr in list(tracks.keys()):
 if tr=='Ferro': x=tracks[tr]
 else:
  x=sf.read('build/'+tr+'.wav',dtype='float32')[0]
  if tr=='Voice' or tr=='Echoes':
   for bar in (9,11,12,14,25,27,32,33,34,35):
    cut(x,bar*4+1.90,bar*4+3.95,.95)
   for bar in (8,10,24,26):
    cut(x,bar*4-.1,bar*4+1.84,.84 if bar in (8,24) else .55)
   for bar in (13,15):cut(x,bar*4-.1,bar*4+2,.5)
   x+=tracks[tr]
  if tr=='Drums':
   for k in np.arange(0,160,.25):
    i=round(k*B*SR)
    if np.max(abs(x[i:i+1200,0]))<.77:continue
    t=seconds(.13)
    snap=np.sin(2*np.pi*(195*t+5*(1-np.exp(-t*130))))*.57*np.exp(-45*t)
    snap+=filt(rng.normal(size=len(t)),[1300,6800],'bandpass')*.48*np.exp(-t*125)
    x[i:i+len(t)]+=snap[:,None]
  if tr=='Brass':
   for bar in [*range(8,16),*range(24,32)]:x[int(bar*4*B*SR):int((bar+1)*4*B*SR)]*=1.31
 for b,d in [(32,.445),(64,.65),(96,.595),(128,.27),(144,.44)]:
  cut(x,b-d,b-.005,.94 if tr!='Voice' else .44)
 sf.write('build/dub-'+tr+'.wav',x,SR,'FLOAT')

