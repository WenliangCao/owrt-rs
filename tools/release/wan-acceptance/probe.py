#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Ordinary DHCP lease + usable DNS/TCP on two private veth-only networks."""
import hashlib
import json
import os
import runpy
from pathlib import Path
import shutil
import signal
import socket
import subprocess as sp
import sys
import time

src, dest, label = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), sys.argv[3]
if not __debug__ or os.uname().machine != 'aarch64' or os.getuid() != 0:
    raise SystemExit('requires the private native ARM CI runner')
if not os.environ.get('OUTER_NET') or os.readlink('/proc/self/ns/net') == os.environ['OUTER_NET']:
    raise SystemExit('refusing to use the outer network')
if not os.environ.get('OUTER_MNT') or os.readlink('/proc/self/ns/mnt') == os.environ['OUTER_MNT']:
    raise SystemExit('refusing to use the outer mount namespace')
def call(*args, **kw):
    return sp.run(args, check=True, stdout=sp.PIPE, stderr=sp.PIPE, **kw).stdout
assert {row['ifname'] for row in json.loads(call('ip','-j','link','show'))} == {'lo'}
assert not json.loads(call('ip','-j','route','show','default'))
dest.mkdir(mode=0o700)
root=dest/'root'; call('cp','-a','--',str(src),str(root))
# Source images stay immutable. This exact, ordinary site configuration exists
# only in the copied root; production hotplug/event scripts are not replaced.
(root/'etc/config/network').write_text("""config interface 'loopback'
 option device 'lo'
 option proto 'static'
 option ipaddr '127.0.0.1/8'
config interface 'wan'
 option device 'owwan0'
 option proto 'dhcp'
 option hostname 'owrt-wan-test'
config interface 'wan6'
 option device 'owwan0'
 option proto 'dhcpv6'
 option reqaddress 'force'
 option reqprefix 'no'
""")
(root/'etc/config/firewall').write_text("""config defaults
 option input 'REJECT'
 option output 'ACCEPT'
 option forward 'REJECT'
config zone
 option name 'wan'
 list network 'wan'
 option input 'REJECT'
 option forward 'REJECT'
 option output 'ACCEPT'
""")
for d in ('tmp','dev','sys','proc'):
    (root/d).mkdir(exist_ok=True)
call('mount','-t','tmpfs','-o','mode=755,size=16m','tmpfs',str(root/'tmp'))
call('mount','-t','tmpfs','-o','mode=755,size=1m','tmpfs',str(root/'dev'))
for node,mode,minor in [('null','666',3),('zero','666',5),('random','444',8),('urandom','444',9)]:
    call('mknod','-m',mode,str(root/'dev'/node),'c','1',str(minor))
(root/'dev/fd').symlink_to('/proc/self/fd')
for d in ('run/ubus','lock','state','resolv.conf.d','log'):
    (root/'tmp'/d).mkdir(parents=True,exist_ok=True)
call('mount','-t','proc','-o','nosuid,nodev,noexec','proc',str(root/'proc'))
call('mount','-t','sysfs','-o','ro,nosuid,nodev,noexec','sysfs',str(root/'sys'))
# No guest process can mount, load modules, reboot, or access an outside NIC.
base=['setpriv','--bounding-set=-sys_admin,-sys_module,-sys_time,-sys_boot','--','chroot',str(root)]
env={'PATH':'/usr/sbin:/usr/bin:/sbin:/bin','HOME':'/','LC_ALL':'C'}
children=[];logs={}; clock=time.monotonic
def start(name,cmd,env_=None):
    log=(dest/(name+'.log')).open('wb'); logs[name]=log
    p=sp.Popen(cmd,stdout=log,stderr=sp.STDOUT,env=env_,start_new_session=True)
    children.append(p);return p
def wait(check,timeout,what):
    until=clock()+timeout; last=None
    while clock()<until:
        try:
            last=check()
            if last:return last
        except (OSError,ValueError,sp.SubprocessError) as e:
            last=str(e)
        time.sleep(.15)
    raise RuntimeError(f'timeout: {what}; last={last}')
def guest(*args,timeout=3):
    return call(*base,*args,env=env,timeout=timeout)
def status():
    v=json.loads(guest('/bin/ubus','-t','1','call','network.interface.wan','status'))
    return v if (v.get('up') is True and any(d.get('address')=='192.0.2.40' and d.get('mask')==24 for d in v.get('ipv4-address',[]))) else None
def routed():
    v=json.loads(call('ip','-j','route','get','192.0.2.1'))
    return v if v and v[0].get('dev')=='owwan0' and v[0].get('prefsrc')=='192.0.2.40' else None
def dns():
    for typ,expected in [('A','192.0.2.19'),('AAAA','2001:db8::19')]:
        p=sp.run(base+['/usr/bin/nslookup','-type='+typ,'origin.acceptance.test','192.0.2.1'],
                 env=env,stdout=sp.PIPE,stderr=sp.STDOUT,timeout=6)
        answer=p.stdout.decode(errors='replace')
        if p.returncode or 'origin.acceptance.test' not in answer or expected not in answer:
            raise ValueError(f'normal {typ} DNS lookup exited {p.returncode}: {answer!r}')
    return True
def ack_count():
    return (dest/'dhcp.log').read_bytes().count(b'DHCPACK(')
def exchange(sock, msg):
    sock.sendall(msg);reply=b''
    while len(reply)<len(msg):
        part=sock.recv(len(msg)-len(reply))
        if not part:raise ValueError('premature TCP close')
        reply+=part
    if reply!=msg:raise ValueError('incorrect TCP reply')
sample={'product':label,'network':'private veth pair; native Linux runner kernel, not Filogic','board':False,
        'netifd_sha256':hashlib.sha256((root/'sbin/netifd').read_bytes()).hexdigest()}
try:
    holder=start('peer',['unshare','--net','--','sleep','240']); peerfd=f'/proc/{holder.pid}/ns/net'
    wait(lambda: os.readlink(peerfd)!=os.readlink('/proc/self/ns/net'),4,'separate peer namespace')
    ns=['nsenter',f'--net={peerfd}','--'];call('ip','link','set','lo','up')
    call('ip','link','add','owwan0','type','veth','peer','name','owsrv0')
    call('ip','link','set','owsrv0','netns',str(holder.pid));call('ip','link','set','owwan0','up')
    call(*ns,'ip','link','set','lo','up');call(*ns,'ip','addr','add','192.0.2.1/24','dev','owsrv0')
    call(*ns,'ip','link','set','owsrv0','up');call(*ns,'ip','-6','addr','add','2001:db8:18::1/64','dev','owsrv0','nodad')
    assert not json.loads(call(*ns,'ip','-j','route','show','default'))
    assert {q['ifname'] for q in json.loads(call(*ns,'ip','-j','link','show'))} == {'lo','owsrv0'}
    start('dhcp',ns+['dnsmasq','--no-daemon','--conf-file=/dev/null','--no-resolv','--no-hosts','--user=root','--group=root',
         '--interface=owsrv0','--bind-interfaces','--dhcp-authoritative','--no-ping','--log-dhcp',
         '--dhcp-range=192.0.2.40,192.0.2.40,255.255.255.0,5m','--dhcp-option=3,192.0.2.1','--dhcp-option=6,192.0.2.1',
         '--enable-ra','--ra-param=owsrv0,5,120','--dhcp-range=2001:db8:18::10,2001:db8:18::30,64,5m',
         '--local=/acceptance.test/','--host-record=origin.acceptance.test,192.0.2.19,2001:db8::19','--log-queries',
         '--dhcp-leasefile='+str(dest/'leases'),'--pid-file='+str(dest/'dnsmasq.pid')])
    start('tcp',ns+[sys.executable,'-u','-c',"""import socket
with socket.create_server(('192.0.2.1',18080)) as s:
 print('ready',flush=True)
 with s.accept()[0] as c:
  while d:=c.recv(1024):c.sendall(d)
"""])
    wait(lambda: b'ready' in (dest/'tcp.log').read_bytes(),4,'peer TCP service')
    start('ubusd',base+['/sbin/ubusd'],env)
    wait(lambda: (root/'tmp/run/ubus/ubus.sock').is_socket(),10,'installed ubusd')
    t0=clock();start('netifd',base+['/sbin/netifd'],env)
    sample['first_lease']=wait(status,42,'actual shipped DHCP client and lease event')
    sample['route']=wait(routed,5,'kernel-selected veth route')
    assert ack_count()>=1
    assert dns(); sock=socket.create_connection(('192.0.2.1',18080),timeout=4)
    with sock:
        assert sock.getsockname()[0]=='192.0.2.40'
        exchange(sock,b'initial-connection\n')
        sample['to_first_tcp_ms']=round((clock()-t0)*1000)
        # Ask the public netifd interface to renew, not a crafted packet or
        # a synthetic notify_proto event. Verify the server actually ACKs.
        first=ack_count();guest('/bin/ubus','call','network.interface.wan','renew')
        wait(lambda:ack_count()>first,30,'second real DHCPACK after ordinary renew')
        wait(status,8,'post-renew interface'); assert dns()
        exchange(sock,b'same-connection-after-lease-renewal\n')
        sample['same_tcp_across_renew']=True
    # Compile/check the installed firewall policy against actual interface
    # state; never load it into the runner or call module loading tools.
    fw=guest('/sbin/fw4','print',timeout=15)
    assert b'table inet fw4' in fw and b'owwan0' in fw
    sample['fw4_rules_bytes']=len(fw); sample['dhcp_acknowledgements']=ack_count()
    sample['https']=runpy.run_path(str(Path(__file__).with_name('https.py')))['check'](root,label,base,env,start,wait)
    sample['ipv6']=runpy.run_path(str(Path(__file__).with_name('ipv6.py')))['check'](dest,ns,start,wait,guest,call,exchange)
    sample['ok']=True
finally:
    if not sample.get('ok'):
        # Only the already verified private veth-only namespace. Preserve
        # interface/status and peer transactions before stopping services.
        for name,cmd in [('isolated-ipv6-addresses',['ip','-j','-6','addr','show']),
                         ('isolated-ipv6-routes',['ip','-j','-6','route','show','table','all']),
                         ('wan6-status',base+['/bin/ubus','-t','1','call','network.interface.wan6','status'])]:
            try:
                x=sp.run(cmd,stdout=sp.PIPE,stderr=sp.STDOUT,timeout=3,env=env if name=='wan6-status' else None)
                (dest/(name+'.log')).write_bytes(x.stdout[:24000]);print(name,x.stdout[:1600].decode(errors='replace'),flush=True)
            except OSError:pass
            except sp.TimeoutExpired:pass
    for p in reversed(children):
        if p.poll() is None:
            try:os.killpg(p.pid,signal.SIGTERM)
            except ProcessLookupError:pass
    for p in children:
        try:p.wait(2)
        except sp.TimeoutExpired:p.kill();p.wait()
    for f in logs.values():f.close()
    (dest/'wan-result.json').write_text(json.dumps(sample,indent=2)+'\n')
    print(json.dumps(sample,sort_keys=True),flush=True)
    if not sample.get('ok'):
        for name in ('netifd','ubusd','dhcp','tcp','tcp6','uhttpd-https-der','uhttpd-https-pem-chain'):
            f=dest/(name+'.log')
            if f.exists():print(name, f.read_text(errors='replace')[-900:],flush=True)
