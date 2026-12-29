#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Ordinary DNS requests to disposable local daemons using installed firmware files."""
import os
from pathlib import Path
import signal
import socket
import struct
import subprocess as sp
import time

def dns(rootlist,names,shared,environment,chroot):
    # Caller already verified the private network namespace. Bringing only
    # loopback up never sends a packet outside this test or changes a router.
    sp.run(['ip','link','set','lo','up'],check=True)
    file=shared/'release.hosts';conf=shared/'release.dns'
    conf.write_text('port=15353\nlisten-address=127.0.0.1\nbind-interfaces\nno-resolv\nno-hosts\n'
                    'local=/qual.test/\nlocal-ttl=37\naddn-hosts=/tmp/release.hosts\n'
                    'user=root\ngroup=root\npid-file=/tmp/release.pid\nlog-facility=/tmp/release.log\n')
    def send(qtype,tcp):
        wire=struct.pack('!HHHHHH',0x2456,0x0100,1,0,0,0)+b'\x05probe\x04qual\x04test\0'+struct.pack('!HH',qtype,1)
        with socket.socket(socket.AF_INET,socket.SOCK_STREAM if tcp else socket.SOCK_DGRAM) as so:
            so.settimeout(.75);so.connect(('127.0.0.1',15353))
            if tcp:
                so.sendall(struct.pack('!H',len(wire))+wire)
                def receive(n):
                    result=bytearray()
                    while len(result)<n:
                        part=so.recv(n-len(result))
                        if not part:raise ValueError('incomplete local TCP reply')
                        result.extend(part)
                    return bytes(result)
                data=receive(struct.unpack('!H',receive(2))[0])
            else:
                so.sendall(wire);data=so.recv(2048)
        ident,flags,questions,answers,_,_=struct.unpack_from('!HHHHHH',data)
        if ident!=0x2456 or flags&0x800f!=0x8000 or (questions,answers)!=(1,1):
            raise ValueError(('unexpected ordinary DNS answer',ident,flags,questions,answers))
        i=len(wire)
        if data[i]&0xc0 == 0xc0:i+=2
        else:
            while data[i]:i+=data[i]+1
            i+=1
        typ,cls,ttl,length=struct.unpack_from('!HHIH',data,i)
        if (typ,cls,ttl)!=(qtype,1,37) or length != (4 if qtype==1 else 16):raise ValueError((typ,cls,ttl,length))
        return socket.inet_ntop(socket.AF_INET if qtype==1 else socket.AF_INET6,data[i+10:i+10+length])
    rows=[]
    for root,name in zip(rootlist,names):
        file.write_text('192.0.2.10 probe.qual.test\n2001:db8::10 probe.qual.test\n')
        p=sp.Popen([chroot,str(root),'/usr/sbin/dnsmasq','--keep-in-foreground','--conf-file=/tmp/release.dns'],
                   env=environment,stdout=sp.DEVNULL,stderr=sp.PIPE)
        try:
            for stage,ip in [('initial','192.0.2.10'),('SIGHUP','192.0.2.11')]:
                if stage=='SIGHUP':
                    file.write_text('192.0.2.11 probe.qual.test\n2001:db8::10 probe.qual.test\n')
                    p.send_signal(signal.SIGHUP)
                deadline=time.monotonic()+7
                while time.monotonic()<deadline:
                    if p.poll() is not None:raise ValueError((name,p.returncode,p.stderr.read(),(shared/'release.log').read_text()[-500:] if (shared/'release.log').is_file() else ''))
                    try:
                        if send(1,False)==ip:break
                    except (OSError,ValueError):pass
                    time.sleep(.025)
                else:raise TimeoutError((name,stage))
                for typ,expected in [(1,ip),(28,'2001:db8::10')]:
                    for tcp in (False,True):
                        got=send(typ,tcp)
                        if got!=expected:raise ValueError((name,stage,typ,tcp,got,expected))
                        rows.append(dict(root=name,stage=stage,type=typ,transport='TCP' if tcp else 'UDP',address=got,ttl=37))
        finally:
            p.terminate()
            try:p.wait(2)
            except sp.TimeoutExpired:p.kill();p.wait()
    return rows
