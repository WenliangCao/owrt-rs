#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Bounded normal ubus client load: resident daemon PSS and its own task CPU.
Use only the PID of a child we started from a product binary. No other
processes/devices and no kernel profiling switches are read or changed.
"""
from pathlib import Path
import statistics
import subprocess as sp
import time


def measure(names, roots, shared, env, cmd, unity):
    n=64; sample=[]
    def counters(pid):
        proc=Path('/proc')/str(pid)
        smaps={k:int(v.split()[0]) for line in (proc/'smaps_rollup').read_text().splitlines() if ':' in line
               for k,v in [line.split(':',1)] if k in ('Pss','Rss','Private_Clean','Private_Dirty')}
        if set(smaps)!={'Pss','Rss','Private_Clean','Private_Dirty'}:raise ValueError(('missing kernel memory counters',smaps))
        stat=(proc/'schedstat').read_text().split()
        return {'rss_kib':smaps['Rss'],'pss_kib':smaps['Pss'],'private_kib':smaps['Private_Clean']+smaps['Private_Dirty'],
                'server_oncpu_ns':int(stat[0]),'descriptors':len(list((proc/'fd').iterdir()))}
    # Balanced, with a new daemon each time; always the identical stock .7
    # client. A /proc sample is not RSS of all services or of the board.
    for r in range(len(roots)):
        for j in range(len(roots)):
            i=(j+r)%len(roots);server=names[i];socket=shared/'measure.sock'
            if socket.exists():raise ValueError('previous test socket still present')
            args=('/bin/ubus','-s','/tmp/measure.sock','-t','2','list')
            p=sp.Popen(cmd(roots[i],'/sbin/ubusd','-s','/tmp/measure.sock'),env=env,stdout=sp.DEVNULL,stderr=sp.PIPE)
            try:
                end=time.monotonic()+4
                while not socket.is_socket():
                    if p.poll() is not None or time.monotonic()>end:raise ValueError((server,'server not ready'))
                    time.sleep(.005)
                reference=unity(roots[0],*args)
                if reference.returncode:raise ValueError((server,reference.stderr))
                for _ in range(3):
                    q=unity(roots[0],*args)
                    if q.returncode or q.stdout!=reference.stdout:raise ValueError((server,'warm-up mismatch'))
                pre=counters(p.pid)
                for _ in range(n):
                    q=unity(roots[0],*args)
                    if q.returncode or q.stdout!=reference.stdout:raise ValueError((server,'reply mismatch'))
                post=counters(p.pid)
                diff=post['server_oncpu_ns']-pre['server_oncpu_ns']
                if diff<0:raise ValueError('kernel on-CPU counter decreased')
                sample.append({'product':server,'round':r,'calls':n,'before':pre,'after':post,
                               'server_oncpu_ns_per_query':diff/n if diff else None})
            finally:
                p.terminate()
                try:p.wait(2)
                except sp.TimeoutExpired:p.kill();p.wait()
                socket.unlink(missing_ok=True)
    for name in names:
        rows=[s for s in sample if s['product']==name]; times=[s['server_oncpu_ns_per_query'] for s in rows if s['server_oncpu_ns_per_query'] is not None]
        print(f"{name} real ubusd: {len(rows)} fresh daemons x {n} stock-client calls, median resident PSS {statistics.median(s['after']['pss_kib'] for s in rows)} KiB, RSS {statistics.median(s['after']['rss_kib'] for s in rows)} KiB, daemon CPU {round(statistics.median(times)) if times else 'unavailable'} ns/query; isolated ARM runner only")
    return {'operation':'normal ubus list via one fixed stock .7 client; actual server-only smaps_rollup and schedstat; fresh daemons; not target-board footprint or total system CPU','samples':sample}
