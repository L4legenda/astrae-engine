import json, re, subprocess, concurrent.futures
from pathlib import Path
from urllib.parse import quote
for folder in ['build','instruments']:
 Path(folder).mkdir(exist_ok=True)
def get(url,dest):
 if not Path(dest).exists():
  subprocess.run(['curl.exe','-fsSL','--retry','3',url,'-o',dest],check=True)
rev='825e240ee518103e11903c49f42983914ed713cc'
get('https://api.github.com/repos/peastman/sso/git/trees/'+rev+'?recursive=1','build/sso.json')
get('https://raw.githubusercontent.com/peastman/sso/'+rev+'/LICENSE','instruments/Sonatina-LICENSE.txt')
base='https://huggingface.co/rhasspy/piper-voices/resolve/main/pt/pt_BR/faber/medium/'
get(base+'MODEL_CARD','instruments/faber-MODEL-CARD.txt')
for ext in ['.onnx','.onnx.json']:
 get(base+'pt_BR-faber-medium'+ext,'instruments/voice'+ext)
data=json.loads(Path("build/sso.json").read_text(encoding="utf8"))
def fetch(item):
 p=item['path']
 if '/Samples/' not in p or not p.endswith('.wav'):return
 n=p.split('/')[-1]
 if not re.search(r'^(chorus-(male-[ag]2|male-[ceg]#?3|male-c#4|female-[age]4|female-[ceg]#?5)|1st-violins-(stc-rr[12]|sus)-[a-g]#?[45]|celli-(stc-rr[12]|sus)-[a-g]#?[23]|(trombones|horns)-stc-rr1-[a-g]#?[23]|trumpets-(stc-rr1|sus)-[a-g]#?[45]|bass_drum-f|tambourine-hit-f|snare-rh-ff|cymbal_roll-a-f|conga-opn-rr1|chimes-[cg]5)\.wav$',n):return
 out=Path('instruments')/n
 if out.exists() and out.stat().st_size==item['size']:return
 url='https://raw.githubusercontent.com/peastman/sso/'+rev+'/'+quote(p)
 subprocess.run(['curl.exe','-fsSL','--retry','3','--max-time','40',url,'-o',str(out)],check=True)
 assert out.stat().st_size==item['size'],n
with concurrent.futures.ThreadPoolExecutor(9) as pool:list(pool.map(fetch,data['tree']))

