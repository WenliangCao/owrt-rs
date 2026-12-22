#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Run the actual .7 stock, v0.6.0 and candidate user programs on one ARM CI.

Caller provides a private mount, IPC, PID and network namespace. The only
shared object is this disposable directory of UNIX sockets/config fixtures.
No boot timing, radio, board memory or throughput is inferred from this run.
"""
import hashlib
import itertools
import json
import os
from pathlib import Path
import platform
import runpy
import shutil
import statistics
import subprocess as sp
import sys
import time

rootlist = [Path(p).resolve() for p in sys.argv[1:4]]
output = Path(sys.argv[4]).resolve()
if len(sys.argv) not in (5,6):raise SystemExit('three product roots and optional two-program previous-main control required')
if len(sys.argv)==6:rootlist.append(Path(sys.argv[5]).resolve())
if not __debug__ or platform.machine() != 'aarch64' or os.getuid() != 0 or len(set(rootlist))!=len(rootlist):
    raise SystemExit('requires isolated native ARM runner, distinct roots, and Python checks on')
if os.readlink('/proc/self/ns/net') == os.environ.get('HOST_NETWORK_NS'):
    raise SystemExit('network namespace must be distinct')
if not os.environ.get('HOST_NETWORK_NS'):
    raise SystemExit('missing host namespace witness')
output.mkdir()
names = ['stock-25.12.7','owrt-rs-v0.6.0','candidate']
if len(rootlist)==4:
    names.append('pre-migration-main-1f4266b2-full' if os.environ.get('PREVIOUS_KIND')=='full-product' else 'pre-migration-main-1f4266b2-two-programs-on-v0.6.0')
shared = output/'ipc'; shared.mkdir(mode=0o755)
# S10boot creates /var/run. Original ubusd creates the separately compiled
# default socket directory even if -s supplies another socket. /var -> /tmp.
(shared/'run').mkdir(mode=0o755)
for root in rootlist:
    assert not (root/'tmp').is_symlink()
    (root/'tmp').mkdir(exist_ok=True,mode=0o755)
    sp.run(['mount','--bind',shared,root/'tmp'],check=True)

    # Real daemon startup expects minimal normal Linux process devices. Only
    # create these in private ephemeral mounts; do not bind the runner /dev.
    for d in ('dev','proc'):
        assert not (root/d).is_symlink()
        (root/d).mkdir(mode=0o755,exist_ok=True)
    sp.run(['mount','-t','tmpfs','-o','nosuid,noexec,size=1m','tmpfs',root/'dev'],check=True)
    import stat
    for node,minor in [('null',3),('zero',5),('random',8),('urandom',9)]:
        os.mknod(root/'dev'/node,stat.S_IFCHR|0o666,os.makedev(1,minor))
    sp.run(['mount','-t','proc','-o','nosuid,noexec,nodev','proc',root/'proc'],check=True)

env={'PATH':'/usr/sbin:/usr/bin:/sbin:/bin','TZ':'UTC','LC_ALL':'C','HOME':'/tmp'}
chroot=shutil.which('chroot')
assert chroot
def cmd(root,*args):
    return [chroot,str(root),*args]
def unity(root,*args):
    return sp.run(cmd(root,*args),env=env,stdout=sp.PIPE,stderr=sp.PIPE,timeout=4)
def measure(root,*args):
    t=time.perf_counter_ns()
    proc=sp.Popen(cmd(root,*args),env=env,stdout=sp.PIPE,stderr=sp.DEVNULL)
    try:
        # Fixed, local read-only request. Bound a stalled binary even if it
        # closes stdout without exiting; wait4 supplies per-child counters.
        stdout=proc.stdout
        assert stdout is not None
        deadline=time.monotonic()+4
        while time.monotonic()<deadline:
            pid,status,usage=os.wait4(proc.pid,os.WNOHANG)
            if pid:
                proc.returncode=os.waitstatus_to_exitcode(status)
                data=stdout.read(); stdout.close()
                if proc.returncode:raise ValueError((args,proc.returncode))
                return data,{'elapsed_ns':time.perf_counter_ns()-t,'cpu_us':round(1e6*(usage.ru_utime+usage.ru_stime)),
                             'launcher_inclusive_maxrss_kib':usage.ru_maxrss}
            time.sleep(.0001)
        raise TimeoutError(args)
    finally:
        if proc.returncode is None:
            proc.kill();proc.wait()

# Complete user entry points: independent client / daemon matrix, no synthetic
# replacement daemon and no host or router sockets. An empty list is legal but
# only counts after the request/response completed successfully.
matrix=[]
for server,root in zip(names,rootlist):
    socket=shared/'bus.sock'
    if socket.exists():socket.unlink()
    daemon=sp.Popen(cmd(root,'/sbin/ubusd','-s','/tmp/bus.sock'),env=env,stdout=sp.DEVNULL,stderr=sp.PIPE)
    try:
        end=time.monotonic()+4
        while not socket.exists() and time.monotonic()<end:
            if daemon.poll() is not None:raise ValueError((server,daemon.returncode,daemon.stderr.read()))
            time.sleep(.01)
        assert socket.is_socket(), server
        outputs=[]
        for client,cr in zip(names,rootlist):
            r=unity(cr,'/bin/ubus','-s','/tmp/bus.sock','-t','2','list')
            if r.returncode:raise ValueError((server,client,r.returncode,r.stderr))
            outputs.append(r.stdout)
            matrix.append({'server':server,'client':client,'list':r.stdout.decode().splitlines()})
        assert all(v==outputs[0] for v in outputs),server
    finally:
        daemon.terminate()
        try:daemon.wait(3)
        except sp.TimeoutExpired:daemon.kill();daemon.wait()
        socket.unlink(missing_ok=True)

resources=runpy.run_path(str(Path(__file__).parent.parent/'firmware-acceptance'/'ubus-resources.py'))['measure'](
    names,rootlist,shared,env,cmd,unity)

# Compare the ABI of the UCI CLI against installed C, then run one normal
# existing-key lookup. Balanced six orderings per round reduce order bias.
fixture=shared/'cfg';fixture.mkdir()
bench=[]
for count in [128,1024]:
    file=fixture/'sample'
    file.write_text(''.join(f"config test 's{i}'\n\toption tag 'v{i}'\n\tlist host 'a'\n\tlist host 'b'\n" for i in range(count)))
    args=('/sbin/uci','-q','-c','/tmp/cfg','get',f'sample.s{count-1}.tag')
    expected=f'v{count-1}\n'.encode()
    for root in rootlist:
        assert unity(root,*args).stdout==expected
        assert unity(root,'/sbin/uci','-q','-c','/tmp/cfg','get','sample.s0.host').stdout==b'a b\n'
    rows=[[] for _ in names]
    for _ in range(3):
        for order in itertools.permutations(range(len(rootlist))):
            for idx in order:
                raw,stats=measure(rootlist[idx],*args)
                assert raw==expected
                rows[idx].append(stats)
    for name,samples in zip(names,rows):
        bench.append({'image':name,'sections':count,'samples':samples,
             'median':{k:statistics.median(s[k] for s in samples) for k in samples[0]}})
# Fast fixture replaces only UCI and ubusd, so testing its stock dnsmasq
# would mislabel C as Rust. Always test both real released binaries; add
# the genuinely new PGO binary only when the final firmware has been built.
dnscount=(len(rootlist) if os.environ.get('PREVIOUS_KIND')=='full-product' else 3) if os.environ['CANDIDATE_KIND']=='final firmware candidate' else 2
dns=runpy.run_path(str(Path(__file__).with_name('dns-boundary.py')))['dns']
dns_rows=dns(rootlist[:dnscount],names[:dnscount],shared,env,chroot)
print(f'{len(dns_rows)} normal A/AAAA, TCP/UDP and reload checks across {dnscount} actually distinct firmware binaries')
# The old project root carries the byte-identical official .6 libz; .7
# dropped its downstream ARM inflate patches. Compare actual implementations,
# not zlib in the host Python. Only include a candidate for the *full* image.
shutil.copy2(os.environ['ZLIB_PROBE'],shared/'zlib-probe')
zroots=rootlist[:dnscount];znames=names[:dnscount]
for idx,root in enumerate(zroots):
    comp=unity(root,'/tmp/zlib-probe','encode',f'/tmp/wire-{idx}.z')
    if comp.returncode:raise ValueError((znames[idx],comp.stdout,comp.stderr))
zrows=[]
for round in range(6):
    for writer in range(dnscount):
        for reader in (range(dnscount) if round%2==0 else reversed(range(dnscount))):
            dec=unity(zroots[reader],'/tmp/zlib-probe','decode',f'/tmp/wire-{writer}.z')
            if dec.returncode:raise ValueError((znames[writer],znames[reader],dec.stderr))
            version,nbytes,ns=dec.stdout.decode().split()
            zrows.append(dict(writer=znames[writer],reader=znames[reader],version=version,
                              round=round,bytes=int(nbytes),elapsed_ns=int(ns)))
for idx,name in enumerate(znames):
    times=[x['elapsed_ns'] for x in zrows if x['reader']==name]
    print(f'{name} libz: n={len(times)}, 16 MiB decoded per sample, median {statistics.median(times)/1e6:.3f} ms; ARM runner, not Cortex-A53')
# Honest four-product comparison only: a quick two-binary substitute does
# not supply a meaningful candidate DNS executable or product denominator.
dns_resources = None
if os.environ.get('PREVIOUS_KIND')=='full-product' and len(rootlist)==4:
    loader=Path(__file__).resolve().parents[1]/'firmware-acceptance/dns-resources.py'
    dns_resources=runpy.run_path(str(loader))['measure'](names,rootlist,shared,env,chroot)
receipt={'environment':'native ARM CI, private chroot/network/mount/PID namespaces; not AX3000T and not full-system boot',
         'candidate':os.environ['CANDIDATE_KIND'], 'cpu':platform.uname().machine, 'timing':'includes chroot, launch, wait loop; compare within this run only',
         'binaries':{name:{p:hashlib.sha256((root/p).read_bytes()).hexdigest() for p in ('sbin/uci','sbin/ubusd','bin/ubus')} for name,root in zip(names,rootlist)},
         'ubus_matrix':matrix,'ubusd_resource_measurement':resources,'uci':bench,'dns_reload':dns_rows,'dns_resource_measurement':dns_resources,'libz_cross_read':zrows}
(output/'result.json').write_text(json.dumps(receipt,sort_keys=True,indent=2)+'\n')
print(f'{len(matrix)} real ubus endpoint pairs; {sum(len(b["samples"]) for b in bench)} normal CLI lookups')
for row in bench:
    m=row['median']
    print(f"{row['image']} {row['sections']} UCI sections, n={len(row['samples'])}: "
          f"{m['elapsed_ns']/1e6:.3f} ms elapsed, {m['cpu_us']:.0f} µs CPU, "
          f"{m['launcher_inclusive_maxrss_kib']:.0f} KiB launcher-inclusive peak RSS")
