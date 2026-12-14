import sys, re, json, csv, hashlib
from pathlib import Path
p=Path(sys.argv[1]); out=Path(__file__).resolve().parents[2]/'docs/reviews/ax3000t-accept-20261214'
def write(name,header,rows):
 with (out/name).open('w') as dest:
  w=csv.writer(dest,lineterminator='\n');w.writerow(header.split());w.writerows(rows)
rows=[];answers={}
for name in ['manage2','manage3']:
 blocks=(p/name).read_text().split('WINDOW ')[1:];assert len(blocks)==16
 for seq,b in enumerate(blocks,1):
  ids=re.findall(r'(?m)^([0-9a-f]{64})  /proc/',b);assert len(ids)==3
  replies=re.findall(r'(?m)^reply (\d+) (.+)$',b);results=[]
  for t,data in replies:
   key='static'
   if data!='ok':
    obj=json.loads(data); assert obj['id']==7 and obj['jsonrpc']=='2.0'
    if 'error' in obj:
     assert obj['error']['code']==-32002 and name=='manage2';key='denied'
    else:
     rc,val=obj['result'];assert rc==0 and len(val) in (2,24);key='version' if len(val)==2 else 'features'
    digest=hashlib.sha256(json.dumps(obj,sort_keys=True).encode()).hexdigest()
    assert answers.setdefault(key,digest)==digest
   results.append(key+'/'+t)
  rows.append([name,seq,b.splitlines()[0],*ids,b.count('cancel\n'),' '.join(results)])
write('management.csv','run seq group http bus rpc cancelled replies_us',rows)
write('responses.csv','method canonical_sha256',answers.items())
rows=[]
for run in ['combo2','combo3']:
 s=(p/run).read_text();assert s.endswith('RESTORED\n') and s.count('STEP ')==13
 for step in s.split('STEP ')[1:]:
  hashes=re.findall(r'(?m)^([0-9a-f]{64})  /',step);assert len(hashes)>=6 and 'OK\n' in step
  rows.append([run,step.splitlines()[0],*hashes[:6]])
write('selectors.csv','run step validation kmodloader cgi uclient ujail fwtool',rows)
write('defaults.csv','cli fixture',[s.split()[1:] for s in (p/'s4').read_text().splitlines()])
