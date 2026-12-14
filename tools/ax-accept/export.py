from pathlib import Path
import sys,csv,re
root=Path(sys.argv[1]); out=Path(__file__).resolve().parents[2]/'docs/reviews/ax3000t-accept-20261214'
windows=[]; samples=[]; artifacts=set()
for f in sorted(root.glob('*.log'),key=lambda f:f.stat().st_mtime_ns):
 if not re.fullmatch('[uefv][0-9]{2}',f.stem):continue
 text=f.read_text(); ident=f.stem
 name={'e':'empty','u':'uci','v':'validate_data','f':'fwtool'}[ident[0]]
 side={'u06':'N','u07':'V','v02':'N','f02':'N'}.get(ident,'E' if name=='empty' else 'O')
 m=re.search(r'^(\w{64})  root/'+name+'$',text,re.M)
 if m:artifacts.add((name,side,m[1]))
 readings=[]; exits=[]; responses=[];utc=''; n=0
 for line in text.splitlines():
  w=line.split()
  if w[0]=='case': n+=1
  if w[0] in ('sample','pre','transfer','clean','done'):
   readings.append(int(w[-2]));samples.append((ident,n,w[0],w[1] if len(w)==4 else '',*w[-2:]))
  if line.endswith('Z'):utc=line
  if w[0]=='exit': exits.append(w[1:])
  if line=='ready' or line.startswith('port - ') or line.endswith('  root/img'):responses.append(w[0] if len(w[0])==64 else line)
 if exits:
  assert 'clean ' in text and (m or name=='empty')
  assert [x[0] for x in exits]=={'uci':['0','1'],'validate_data':['0','1'],'fwtool':['0','0','1','0'],'empty':['0']}[name]
  assert responses=={'uci':['ready'],'validate_data':['port - 80 = true','port - 65536 = false'],'fwtool':['d204c1530d82d1901699e2e0c60ad32826bdbd5c50a5bd80d20c6ae4db3503cc'],'empty':[]}[name]
 else: assert all(x.startswith('pre ') for x in text.splitlines())
 windows.append([ident,name,side,utc,min(readings),'clean' if exits else 'budget',len(exits)])
 windows[-1].extend(' '.join(x[i] for x in exits) for i in range(4));windows[-1].append('|'.join(responses))
for file,header,data in [('windows','id component side utc min_KiB status calls rc elapsed_us cpu_us rss_KiB results',windows),('samples','id call phase offset_us available_KiB milliC',samples),('artifacts','component side sha256',sorted(artifacts))]:
 with (out/(file+'.csv')).open('w') as fp:
  w=csv.writer(fp,lineterminator='\n');w.writerow(header.split());w.writerows(data)
