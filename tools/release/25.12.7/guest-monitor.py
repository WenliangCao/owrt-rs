#!/usr/bin/env python3
"""Boot a RAM-only arm64 system; no host backend exposed to its guest."""
from pathlib import Path
import os
import selectors
import subprocess as sp
import sys
import time

name, = sys.argv[1:]
if name not in ('stock-25.12.7','owrt-rs-v0.6.0','candidate'): raise SystemExit('unknown fixture')
cmd=['qemu-system-aarch64','-M','virt,accel=tcg','-cpu','cortex-a53','-smp','2','-m','512M',
     '-nodefaults','-display','none','-monitor','none','-serial','stdio','-nic','none','-no-reboot',
     '-kernel','Image','-initrd',name+'.cpio','-append',
     'console=ttyAMA0 earlycon=pl011,0x9000000 rdinit=/sbin/init panic=-1']
log=Path(name+'.log')
p=sp.Popen(cmd,stdin=sp.DEVNULL,stdout=sp.PIPE,stderr=sp.STDOUT)
try:
    with selectors.DefaultSelector() as sel, log.open('wb') as fp:
        sel.register(p.stdout,selectors.EVENT_READ)
        deadline=time.monotonic()+180; tail=b''
        while time.monotonic()<deadline:
            if not sel.select(1):continue
            chunk=os.read(p.stdout.fileno(),8192)
            if not chunk:break
            fp.write(chunk);tail=(tail+chunk)[-16384:]
            if b'OWRT-QUAL-RCS-AND-IPC-PASS' in tail:
                print(name+': PID 1, all rc.d scripts up to observer, system/service/network objects, board RPC, network service and UCI hostname observed')
                break
        else: raise TimeoutError(name)
        if b'OWRT-QUAL-RCS-AND-IPC-PASS' not in tail:raise RuntimeError('guest halted before acceptance')
finally:
    p.terminate()
    try: p.wait(timeout=4)
    except sp.TimeoutExpired:p.kill();p.wait()
    if log.exists():
        lines=log.read_text(errors='replace').splitlines()
        for line in lines:
            if any(k in line.lower() for k in ('initramfs','initrd','rootfs','/sbin/init','kernel command line','failed to execute','owrt-qual')):
                print(line)
        print('\n'.join(lines[-42:]))
