"""One fresh board window. Requires prior manual recovery and sentinel checks."""
import argparse,hashlib,io,pathlib,subprocess,tarfile,time
p=argparse.ArgumentParser()
p.add_argument('--approved',action='store_true',required=True)
p.add_argument('host');p.add_argument('private',type=pathlib.Path);p.add_argument('id')
p.add_argument('pair',choices='empty-E pad-E uci-O uci-V uci-N validate_data-O validate_data-N fwtool-O fwtool-N'.split())
a=p.parse_args(); d=a.private.resolve(); tool,side=a.pair.split('-')
assert a.id.isalnum() and len(a.id)<20
files={'watch':(d/'watch').read_bytes(),**{f:pathlib.Path(__file__).with_name(f).read_bytes() for f in ['cases.sh','lab.sh']}}
if side=='N': files['input']=(d/('uci-suite' if tool=='validate_data' else tool)).read_bytes()
if tool=='pad':files['input']=bytes(528624)
sha=lambda b:hashlib.sha256(b).hexdigest()
expected={'uci-O':'050e9ab320b794f636174536ca4dbca2f615a1c6c37bc19e9ca06bfd6d6e7278','uci-V':'abbdeeab1b7811aa48667860a91843a7d0be14b831b0378f8d115ced16998a5a','validate_data-O':'026625910cd85bf4e286a8374844b7262a5d95a67e7e7d05acf4cb2efa6a993b','fwtool-O':'0b19ce993e83eedcac5a9d742302d717e2aec99fc3055f64cadcd6a3ffa53397'}.get(a.pair,sha(files.get('input',b'')))
buf=io.BytesIO()
with tarfile.open(fileobj=buf,mode='w') as t:
 for name,b in files.items():
  info=tarfile.TarInfo(name);info.size=len(b);info.mode=0o700;t.addfile(info,io.BytesIO(b))
assert buf.tell()<1600000
budget=71680+{'empty':6200,'pad':6750,'uci':6100,'validate_data':6300,'fwtool':6000}[tool]
checks='\n'.join(f'test "$(sha256sum {k}|cut -d" " -f1)" = {sha(v)}' for k,v in files.items())
cmd=f'''set -eu
umask 077
snap() {{ m=$(awk '/MemAvailable:/{{print $2}}' /proc/meminfo); t=$(cat /sys/class/thermal/thermal_zone0/temp); echo "$1 $m $t"; test "$m" -gt "$2" && test "$t" -lt 60000 || exit 90; }}
for i in 1 2 3; do snap pre {budget}; sleep 1; done
test "$(df -k /tmp|awk 'END{{print $4}}')" -gt 40960
test -z "$(uci changes)"
for c in procd ubusd netifd odhcpd dnsmasq rpcd uhttpd; do pidof "$c" >/dev/null; done
test "$(dmesg|grep -Ec 'WARNING:|Oops:|Kernel panic|BUG:|Call trace:|Out of memory' || :)" = 0
x=/tmp/axaccept-{a.id}
mkdir "$x"
trap 'cd /; rm -rf "$x"' EXIT
setsid sh -c 'i=0; while test -d "$1" && test "$i" -lt 15; do sleep 1; i=$((i+1)); done; test ! -d "$1" || rm -rf "$1"' sh "$x" </dev/null >/dev/null 2>&1 &
cd "$x"
tar xf -
{checks}
snap transfer 75776
sh lab.sh --approved {tool} {side} {expected}
snap done 71680
cd /; rm -rf "$x"; trap - EXIT
test ! -e "$x"; snap clean 71680
'''
def state(s):
 tmp=d.parent/'new';tmp.write_text(f'{time.time()} B01 {a.id} {a.pair} {s}\n');tmp.replace(d.parent/'STATE.md')
with (d/(a.id+'.log')).open('xb') as log:
 rows=(d/'health.csv').read_text().splitlines()[1:]
 assert time.time()-(d/'health.csv').stat().st_mtime<16 and all(r.split(',')[4]=='1' for r in rows[-11:])
 state('tmp only, timeout 1s per command, independent cleanup 15s')
 r=subprocess.run(['ssh','-T','-oBatchMode=yes','-oStrictHostKeyChecking=yes',a.host,cmd],input=buf.getvalue(),stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=20)
 log.write(r.stdout);print(r.stdout.decode());state(f'rc={r.returncode} sha={expected} check cleanup before next')
 raise SystemExit(r.returncode)
