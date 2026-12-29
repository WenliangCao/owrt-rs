#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Compare installed DNS daemons with ordinary, sequential, private loopback requests.
All answers are local documentation addresses; no upstream, external interface, or device.
"""
from pathlib import Path
import hashlib
import json
import math
import os
import platform
import shutil
import socket
import stat
import statistics
import struct
import subprocess as sp
import sys
import time

PORT = 15357
QUERIES = 128
ROUNDS = 4
QUESTION = b'\x08resource\x04qual\x04test\0'
A = socket.inet_pton(socket.AF_INET,'192.0.2.20')
AAAA = socket.inet_pton(socket.AF_INET6,'2001:db8::20')


def private_runner():
    host = os.environ.get('HOST_NETWORK_NS')
    if (platform.machine()!='aarch64' or os.geteuid()!=0 or not host or
            host==os.readlink('/proc/self/ns/net') or not __debug__):
        raise SystemExit('requires the private native ARM CI network and ordinary Python')
    links = json.loads(sp.check_output(['ip','-j','link','show'],text=True))
    if [v['ifname'] for v in links]!=['lo']:
        raise SystemExit('DNS load is restricted to an otherwise empty net namespace')
    sp.run(['ip','link','set','lo','up'],check=True)


def exchange(sock, ident, qt):
    q = struct.pack('!HHHHHH',ident,0x0100,1,0,0,0)+QUESTION+struct.pack('!HH',qt,1)
    start=time.perf_counter_ns()
    sock.send(q); data=sock.recv(512)
    elapsed=time.perf_counter_ns()-start
    got,flags,qs,ans,ns,extra=struct.unpack_from('!HHHHHH',data)
    if (got,flags & 0x820f,qs,ans)!=(ident,0x8000,1,1) or data[12:len(q)]!=q[12:]:
        raise ValueError('ordinary DNS question/answer mismatch')
    i=len(q)
    if data[i]&0xc0 == 0xc0:
        i+=2
    else:
        while data[i]:i+=1+data[i]
        i+=1
    typ,cls,ttl,length=struct.unpack_from('!HHIH',data,i)
    expected=A if qt==1 else AAAA
    if (typ,cls,ttl,length,data[i+10:i+10+length])!=(qt,1,37,len(expected),expected):
        raise ValueError('wrong address or TTL')
    return elapsed


def counters(pid):
    proc=Path('/proc')/str(pid)
    memory={k:int(v.split()[0]) for line in (proc/'smaps_rollup').read_text().splitlines()
            if ':' in line for k,v in [line.split(':',1)] if k in ('Pss','Rss','Private_Clean','Private_Dirty','Pss_Anon','Pss_File','Pss_Shmem')}
    tasks={t.name:int((t/'schedstat').read_text().split()[0]) for t in (proc/'task').iterdir()}
    if not tasks or not {'Pss','Rss','Private_Clean','Private_Dirty'}.issubset(memory): raise ValueError('incomplete process counters')
    return {'tasks':tasks,'pss_kib':memory['Pss'],'rss_kib':memory['Rss'],
            'private_kib':memory['Private_Clean']+memory['Private_Dirty'],
            'anon_pss':memory.get('Pss_Anon'),'file_pss':memory.get('Pss_File'),
            'fd':len(list((proc/'fd').iterdir()))}


def measure(names,roots,shared,environment,chroot):
    private_runner()
    if not names or len(set(names))!=len(names) or len(names)!=len(roots):
        raise ValueError('distinct labelled product roots required')
    (shared/'resource.hosts').write_text('192.0.2.20 resource.qual.test\n2001:db8::20 resource.qual.test\n')
    (shared/'resource.dns').write_text(
        f'port={PORT}\nlisten-address=127.0.0.1\nbind-interfaces\nno-resolv\nno-hosts\n'
        'local=/qual.test/\nlocal-ttl=37\naddn-hosts=/tmp/resource.hosts\nuser=root\ngroup=root\n'
        'pid-file=/tmp/resource.pid\nlog-facility=/tmp/resource.log\n')
    rows=[]
    for r in range(ROUNDS):
        for j in range(len(roots)):
            idx=(r+j)%len(roots);name=names[idx];root=roots[idx]
            p=sp.Popen([chroot,str(root),'/usr/sbin/dnsmasq','--keep-in-foreground','--conf-file=/tmp/resource.dns'],
                       env=environment,stdout=sp.DEVNULL,stderr=sp.PIPE)
            try:
                with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as so:
                    so.settimeout(.75);so.connect(('127.0.0.1',PORT));deadline=time.monotonic()+7
                    while time.monotonic()<deadline:
                        if p.poll() is not None:raise ValueError((name,p.returncode,p.stderr.read()[-500:]))
                        try:exchange(so,0x1101,1);break
                        except OSError:time.sleep(.03)
                    else:raise TimeoutError(name)
                    for i in range(12):exchange(so,i+100,(1,28)[i%2])
                    a=counters(p.pid);rtt=[]
                    for i in range(QUERIES):
                        rtt.append(exchange(so,1000+i,(1,28)[i%2]))
                        time.sleep(.004) # bounded sequential probe, not saturation throughput
                    b=counters(p.pid)
                cpu=(sum(b['tasks'].values())-sum(a['tasks'].values())
                     if set(a['tasks'])==set(b['tasks']) else None)
                ranked=sorted(rtt)
                rows.append(dict(image=name,round=r,measured=QUERIES,warmup=12,
                                 server_cpu_ns_per_answer=None if cpu is None else cpu/QUERIES,
                                 observed_server_threads=len(b['tasks']),server_fds=b['fd'],
                                 pss_before_kib=a['pss_kib'],pss_after_kib=b['pss_kib'],
                                 private_after_kib=b['private_kib'],rss_after_kib=b['rss_kib'],
                                 anon_pss_kib=b['anon_pss'],file_pss_kib=b['file_pss'],
                                 rtt_ns=rtt,p50_ns=statistics.median(rtt),
                                 p95_ns=ranked[math.ceil(.95*QUERIES)-1]))
            finally:
                p.terminate()
                try:p.wait(2)
                except sp.TimeoutExpired:p.kill();p.wait()
    summary={}
    for name in names:
        arm=[d for d in rows if d['image']==name]
        summary[name]={k:statistics.median(v) if (v:=[d[k] for d in arm if d[k] is not None]) else None
                       for k in ('server_cpu_ns_per_answer','p50_ns','p95_ns','pss_after_kib','rss_after_kib','anon_pss_kib','file_pss_kib')}
        print('DNS local UDP',name,'fresh daemons',len(arm),'correct replies',sum(d['measured'] for d in arm),summary[name])
    return dict(scope='native ARM CI, one private loopback socket, alternating local A/AAAA, 4 ms spacing; '
                      'no forwarding, NIC, WAN, saturation, board latency, or whole-system memory claim',
                binaries={n:hashlib.sha256((r/'usr/sbin/dnsmasq').read_bytes()).hexdigest()
                          for n,r in zip(names,roots,strict=True)},summary=summary,runs=rows)


def standalone():
    import argparse
    parser=argparse.ArgumentParser()
    for name in ('stock','previous','output'):parser.add_argument(name,type=Path)
    parser.add_argument('--size-root',type=Path)
    parser.add_argument('--min-size-root',type=Path)
    opt=parser.parse_args();private_runner();out=opt.output.resolve();out.mkdir()
    roots=[opt.stock.resolve(),opt.previous.resolve()]
    names=['stock-25.12.7','exact-previous-main']
    if bool(opt.size_root)!=bool(opt.min_size_root):raise ValueError('both codegen alternatives are required')
    if opt.size_root:
        roots.extend((opt.size_root.resolve(),opt.min_size_root.resolve()))
        names=['stock-25.12.7','release-O3-on-stock','size-s-on-stock','minimum-z-on-stock']
    if len(set(roots)) != len(roots) or any(r == Path('/') or not (r/'etc/openwrt_release').is_file() for r in roots):
        raise ValueError('requires two explicitly extracted product roots')
    shared=out/'scratch';shared.mkdir();(shared/'run').mkdir()
    for root in roots:
        for folder in ('tmp','dev','proc'):
            dst=root/folder
            if dst.is_symlink():raise ValueError(dst)
            dst.mkdir(mode=0o755,exist_ok=True)
        sp.run(['mount','--bind',shared,root/'tmp'],check=True)
        sp.run(['mount','-t','tmpfs','-o','nosuid,noexec,size=1m','tmpfs',root/'dev'],check=True)
        for node,minor in [('null',3),('zero',5),('random',8),('urandom',9)]:
            os.mknod(root/'dev'/node,stat.S_IFCHR|0o666,os.makedev(1,minor))
        sp.run(['mount','-t','proc','-o','nosuid,noexec,nodev','proc',root/'proc'],check=True)
    env=dict(PATH='/usr/sbin:/usr/bin:/sbin:/bin',TZ='UTC',LC_ALL='C',HOME='/tmp')
    if opt.size_root:
        # Keep normal IPv4/IPv6 answer contents, TTL, UDP/TCP and reload as
        # independent correctness controls for all three candidate compilers.
        import runpy
        dns=runpy.run_path(str(Path(__file__).resolve().parents[1]/'25.12.7/dns-boundary.py'))['dns']
        control=dns(roots,names,shared,env,shutil.which('chroot'))
        (out/'normal-dns-controls.json').write_text(json.dumps(control,sort_keys=True,indent=2)+'\n')
    result=measure(names,roots,shared,env,shutil.which('chroot'))
    (out/'dns-results.json').write_text(json.dumps(result,sort_keys=True,indent=2)+'\n')


if __name__=='__main__':standalone()
