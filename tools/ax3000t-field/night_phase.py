"""K5 IPv6 convergence in night_lab.sh's disposable Oracle namespaces."""

import hashlib
import json
import os
from pathlib import Path
import signal
import socket
import subprocess as sp
import sys
import time


# All endpoints use documentation prefixes inside a fresh veth-only network.
PEER = '2001:db8:2::1'
PORT = 18080
ECHO = '''
import socket, sys
s = socket.socket(socket.AF_INET6)
s.bind((sys.argv[1], int(sys.argv[2])))
s.listen(4)
for _ in range(170):
    c, _ = s.accept()
    with c:
        c.settimeout(1)
        c.sendall(c.recv(8))
'''
HOOK = '''#!/bin/sh
read t unused </proc/uptime
count() { set -- $1; echo "$#"; }
echo "$t $2 $(count "${ADDRESSES:-}") $(count "${RA_ADDRESSES:-}") $(count "${RA_ROUTES:-}")" >>/tmp/hooks
exec /lib/netifd/dhcpv6.script "$@"
'''
SERVER = '''config odhcpd 'odhcpd'
 option leasefile '/tmp/leases'
 option hostsdir '/tmp/hosts'
 option piodir '/tmp/pio'
config dhcp 'trial1'
 option interface 'trial1'
 option ra 'server'
 option dhcpv6 '{dhcp}'
 option ra_slaac '{slaac}'
 option ra_default '2'
 list ra_flags '{flag}'
 list ra_flags '{other}'
'''


def run(*args):
    return sp.check_output(args, timeout=2, text=True)


def spawn(*args):
    return sp.Popen(args, stdout=sys.stderr)


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def clock():
    return time.clock_gettime(time.CLOCK_BOOTTIME)


def link_state():
    rows = Path('/proc/net/if_inet6').read_text().splitlines()
    states = [int(v[4], 16) for v in map(str.split, rows) if v[5] == 'trial0' and v[3] == '20']
    if not states:
        return 'absent'
    if any(v & 0x08 for v in states):
        return 'failed'
    return 'tentative' if any(v & 0x40 for v in states) else 'ready'


def advertisement(packet):
    """Reduce the private odhcpd fixture's RA to flags and lifetimes only."""
    flags = packet[5] & 0xc0
    router = int.from_bytes(packet[6:8], 'big')
    options = []
    pos = 16
    while pos < len(packet):
        if pos + 2 > len(packet) or not packet[pos+1]:
            raise ValueError('invalid RA option')
        size = packet[pos+1]*8
        if pos + size > len(packet):
            raise ValueError('short RA option')
        if packet[pos] in (3, 25, 31):
            options.append([packet[pos], int.from_bytes(packet[pos+4:pos+8], 'big')])
        pos += size
    return [flags, router, options]


def echo(src):
    try:
        with socket.socket(socket.AF_INET6) as sock:
            sock.settimeout(0.15)
            if src:
                sock.bind((src, 0))
            sock.connect((PEER, PORT))
            sock.sendall(b'k5')
            return 'ok' if sock.recv(2, socket.MSG_WAITALL) == b'k5' else 'mismatch'
    except OSError as exc:
        return type(exc).__name__ if exc.errno is None else str(exc.errno)


def snapshot(root):
    def ubus(obj, method):
        return json.loads(run('chroot', root, 'ubus', '-t', '1', 'call', obj, method))

    state = ubus('odhcp6c.trial0', 'get_state')
    stats = ubus('odhcp6c.trial0', 'get_statistics')
    net = ubus('network.interface.trial', 'status')
    addr = json.loads(run('ip', '-j', '-6', 'addr', 'show', 'dev', 'trial0'))[0]['addr_info']
    routes = json.loads(run('ip', '-j', '-6', 'route', 'show', 'default'))
    global_ips = [x['local'] for x in addr if x['scope'] == 'global']
    ready = [x['local'] for x in addr if x['scope'] == 'global' and not x.get('tentative')]
    src = [x['target'] for x in state.get('ADDRESSES', [])]
    ra = [x['target'] for x in state.get('RA_ADDRESSES', [])]
    ubus_ips = [x['address'] for x in net.get('ipv6-address', [])]
    keys = {(x.get('from'), x.get('gateway'), x.get('metric')) for x in routes}
    return dict(state=state.get('DHCPV6_STATE'), ia=len(src), slaac=len(ra),
                routes=len(state.get('RA_ROUTES', [])), up=net['up'], applied=len(ubus_ips),
                kernel=len(global_ips), ready=len(ready), same=set(global_ips) == set(ubus_ips),
                ia_match=len(set(src) & set(global_ips)), ra_match=len(set(ra) & set(global_ips)),
                distinct=len(set(src + ra)), defaults=len(routes), keys=len(keys),
                sources=len({x.get('from') for x in routes}),
                metrics=sorted(x.get('metric') for x in routes),
                auto=echo(None), tcp=[echo(ip) for ip in ready[:3]],
                **{k: stats[k] for k in ('dhcp_solicit', 'dhcp_advertise', 'dhcp_request',
                                         'dhcp_reply', 'dhcp_transmit_failures')})


def main(root, variant, profile):
    if (os.getpid() != 2 or os.environ.get('OWRT_BENCH_NAMESPACE') != '1'
            or socket.if_nameindex() != [(1, 'lo')] or not (root/'proc/kmsg').is_fifo()
            or any((root/'etc/config').iterdir()) or (root/'dev/watchdog').exists()
            or (root/'tmp/run/ubus/ubus.sock').exists()):
        raise SystemExit(125)
    proto = profile.startswith('proto')
    mode = profile.removeprefix('proto')
    delayed = ('managed', 'unmanaged', 'single', 'zero', 'default', 'nodns', 'keep')
    if mode not in {*delayed, 'stock', 'steady', 'skip', 'nodad', 'early', 'late', 'dad', 'slaac', 'ia', 'lateia', 'lateslaac'}:
        raise SystemExit(2)
    os.environ.update(PATH='/usr/sbin:/usr/bin:/sbin:/bin')
    # Link-local DAD on the peer begins only after both veth ends are up.
    run('ip', 'link', 'set', 'lo', 'up')
    run('ip', 'link', 'add', 'trial0', 'type', 'veth', 'peer', 'name', 'trial1')
    other = spawn('unshare', '-n', 'sh', '-c', 'touch "$1/tmp/peer"; sleep 50', 'sh', root)
    for _ in range(40):
        if (root/'tmp/peer').exists():
            break
        time.sleep(0.025)
    peer = ['nsenter', '-t', str(other.pid), '-n']
    if not (root/'tmp/peer').exists() or len(json.loads(run(*peer, 'ip', '-j', 'link'))) != 1:
        raise SystemExit(125)
    run('ip', 'link', 'set', 'trial1', 'netns', str(other.pid))
    run(*peer, 'ip', 'link', 'set', 'lo', 'up')
    run(*peer, 'ip', 'link', 'set', 'trial1', 'up')
    run(*peer, 'ip', '-6', 'addr', 'add', '2001:db8:1::1/64', 'dev', 'trial1')
    run(*peer, 'ip', '-6', 'addr', 'add', PEER + '/128', 'dev', 'lo')
    echoer = spawn(*peer, 'python3', '-IBc', ECHO, PEER, str(PORT))
    conf = Path('/proc/sys/net/ipv6/conf/trial0')
    (conf/'accept_ra').write_text('0')
    (conf/'dad_transmits').write_text({'dad': '5', 'nodad': '0'}.get(mode, '1'))
    for folder in ('hosts', 'pio', 'resolv.conf.d'):
        (root/'tmp'/folder).mkdir()
    slaac = profile.endswith('slaac')
    phased = mode in delayed
    flags = not slaac and mode != 'unmanaged'
    server_config = SERVER.format(dhcp='disabled' if slaac else 'server',
        slaac=0 if profile.endswith('ia') else 1,
        flag='managed-config' if flags else 'none', other='other-config' if flags else 'none')
    if mode == 'nodns':
        server_config += " option ra_dns '0'\n"
    (root/'tmp/dhcp').write_text(server_config.replace("option ra 'server'", "option ra 'disabled'")
                                 if phased else server_config)
    config = "config interface 'trial'\n option device 'trial0'\n"
    if proto:
        config += " option proto dhcpv6\n option reqprefix no\n option ra_holdoff 60\n option auto 0\n"
    else:
        config += " option proto night\n"
    (root/'etc/config/network').write_text(config)
    hook = root/'tmp/report6'
    hook.write_text(HOOK)
    hook.chmod(0o755)
    (root/'tmp/hooks').touch()
    bus = spawn('chroot', root, '/sbin/ubusd' if variant == 'R' else '/tmp/test/ubusd-rs')
    time.sleep(0.5)
    run('ip', 'link', 'set', 'trial0', 'up')
    net = spawn('chroot', root, '/sbin/netifd', '-S')
    time.sleep(2.2)
    up = json.loads(run('chroot', root, 'ubus', 'call', 'network.interface.trial', 'status'))['up']
    if up == proto or (conf/'accept_ra').read_text().strip() != '0':
        raise SystemExit(125)
    server_cmd = [*peer, 'chroot', root, '/usr/sbin/odhcpd', '-u', '-f', '-c', '/tmp']
    server = None
    if not mode.startswith('late'):
        started = clock()
        server = spawn(*server_cmd)
        time.sleep(1)
    client_exe = '/tmp/test/odhcp6c-rs' if variant in 'HB' else '/usr/sbin/odhcp6c'
    counts = Path('/proc/net/dev_snmp6/trial0')
    probes = iter([2, 4, 6, 10, 12, 14, 16, 18, 22])
    probe = next(probes)
    record = dict(profile=profile, variant=variant, link=link_state(),
                  dad=int((conf/'dad_transmits').read_text()), points=[], events=[], callbacks=[])
    start = clock()
    if phased:
        listener = socket.socket(socket.AF_INET6, socket.SOCK_RAW, socket.IPPROTO_ICMPV6)
        listener.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, b'trial0\0')
        listener.setblocking(False)
        record['ra'] = []
    if proto or phased or mode in ('steady', 'skip'):
        record['tcp'] = []
    if proto:
        run('chroot', root, 'ubus', 'call', 'network.interface.trial', 'up')
    else:
        os.environ['INTERFACE'] = 'trial'
        record['holdoff'] = {'zero': 0, 'default': 3}.get(mode, 60)
        options = ['-m' + str(record['holdoff'])]
        if mode == 'keep':
            options.append('-L')
        client = spawn('chroot', root, client_exe, *options, '-s', '/tmp/report6', 'trial0')
        client_pid = client.pid
    check = start
    prev = None
    last = start
    gap = 0
    while probe is not None:
        now = clock()
        gap = max(gap, now - last)
        last = now
        snmp = dict(line.split() for line in counts.read_text().splitlines())
        current = (link_state(), int(snmp['Icmp6OutRouterSolicits']), int(snmp['Icmp6InRouterAdvertisements']))
        if prev != current:
            record['events'].append([round((now-start)*1000), *current])
            prev = current
        if not server and now-start >= 2:
            started = clock()
            server = spawn(*server_cmd)
        if phased:
            for _ in range(32):
                try:
                    packet = listener.recv(2048)
                except BlockingIOError:
                    break
                if packet[0] == 134:
                    record['ra'].append([round((now-start)*1000), *advertisement(packet)])
        if phased and now-start >= (2.25 if mode == 'single' else 3) and 'hup' not in record:
            (root/'tmp/dhcp').write_text(server_config)
            server.send_signal(signal.SIGHUP)
            record['hup'] = round((now-start)*1000)
        if mode in ('steady', 'skip') and now-start >= 8 and 'change' not in record:
            (conf/'dad_transmits').write_text('0' if mode == 'skip' else '1')
            record['change'] = [round((now-start)*1000), int((conf/'dad_transmits').read_text())]
        if 'tcp' in record and now >= check:
            rows = Path('/proc/net/if_inet6').read_text().splitlines()
            flags = [int(v[4], 16) for v in map(str.split, rows) if v[5] == 'trial0' and v[3] == '00']
            record['tcp'].append([round((now-start)*1000), echo(None), len(flags),
                                  sum(bool(f & 0x40) for f in flags), sum(not (f & 0x48) for f in flags)])
            check = now + 0.2
        if now-start >= probe:
            if proto:
                # Hash the sole supervised client's image and verify its actual flags.
                # C forks a sleeping child with identical argv. Only count netifd's children.
                children = Path(f'/proc/{net.pid}/task/{net.pid}/children').read_text().split()
                candidates = []
                for child in children:
                    cmd = Path(f'/proc/{child}/cmdline')
                    try:
                        if cmd.read_bytes().split(b'\0')[0].split(b'/')[-1] == b'odhcp6c':
                            candidates.append(cmd)
                    except FileNotFoundError:
                        continue
                if len(candidates) != 1:
                    raise RuntimeError(f'expected one supervised client, got {len(candidates)}')
                args = candidates[0].read_bytes().split(b'\0')
                if not {b'-m60', b'/lib/netifd/dhcpv6.script', b'trial0'}.issubset(args):
                    raise RuntimeError('incorrect flags')
                pid = int(candidates[0].parent.name)
                if probe == 2:
                    client_pid = pid
                elif client_pid != pid:
                    raise RuntimeError('client restarted')
            row = snapshot(root)
            row.update(s=probe, begin=round((now-start)*1000), end=round((clock()-start)*1000))
            record['points'].append(row)
            probe = next(probes, None)
        else:
            time.sleep(0.08)
    record['gap_ms'] = round(gap*1000)
    record['server_ms'] = round((started-start)*1000)
    for line in (root/'tmp/hooks').read_text().splitlines():
        t, action, ia, ra, routes = line.split()
        record['callbacks'].append([round((float(t)-start)*1000), action, int(ia), int(ra), int(routes)])
    record['hashes'] = {key: digest(f'/proc/{process.pid}/exe') for key, process in
                        [('bus', bus), ('net', net), ('server', server)]}
    record['hashes']['client'] = digest(f'/proc/{client_pid}/exe')
    record['hashes']['hook'] = digest(root/'lib/netifd/dhcpv6.script')
    if echoer.poll() is not None or (conf/'accept_ra').read_text().strip() != '0':
        raise SystemExit(125)
    if proto:
        record['hashes']['proto'] = digest(root/'lib/netifd/proto/dhcpv6.sh')
        run('chroot', root, 'ubus', 'call', 'network.interface.trial', 'down')
        for _ in range(40):
            if not Path(f'/proc/{client_pid}').exists():
                break
            time.sleep(0.1)
        record['gone'] = not Path(f'/proc/{client_pid}').exists()
    else:
        client.terminate()
        record['exit'] = client.wait(timeout=4)
    print(json.dumps(record, separators=(',', ':')))


if __name__ == '__main__':
    main(Path(sys.argv[1]), *sys.argv[2:])
