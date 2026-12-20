from pathlib import Path
import subprocess,concurrent.futures
rev='0cd2c034f820c53e83ab22f5c13bd490b9e4de85'
def key(n,v):return ['C','Ds','Fs','A'][(n%12)//3]+str(n//12-1)+'v'+str(v)+'.mp3'
def fetch(filename):
 dst=Path('build')/filename
 if not dst.exists():
  subprocess.run(['curl.exe','--retry','3','-fsSL','https://raw.githubusercontent.com/tambien/Piano/'+rev+'/audio/'+filename,'-o',str(dst)],check=True)
if __name__=='__main__':
 Path('build').mkdir(exist_ok=True)
 with concurrent.futures.ThreadPoolExecutor(6) as pool:list(pool.map(fetch,[key(n,v) for n in range(36,82,3) for v in [1,3]]))
