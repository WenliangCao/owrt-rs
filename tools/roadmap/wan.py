"""Synthetic, off-device DHCP hook replay. No ubus socket, client or live hooks."""
import collections
import csv
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

if not __debug__ or os.geteuid() == 0 or Path('/etc/openwrt_release').exists():
    sys.exit('Use an unprivileged off-device Linux lab with assertions on')
if len(sys.argv) != 5:
    sys.exit('usage: wan.py V_ROOT AARCH64_BLOB_ORACLE HOST_PLAN AARCH64_PLAN')
root, oracle, host, arm = (Path(s).resolve(strict=True) for s in sys.argv[1:])
q = shutil.which('qemu-aarch64')
assert q
pins = {
    'bin/busybox': 'aeeda86015e809106a5d247fd8504ac45e01bde0711f4d80af60fc2885ee923a',
    'lib/ld-musl-aarch64.so.1': '8afe4bccb74f595fd45e3c499c1e7e2520ac03c0881f439a8ccb994bf8d3ee5b',
    'lib/libubox.so.20260213': 'a808d6aeff85a7ba31c8a87dda9496692b0b1b349a6012404f4a76d1fbbe4063',
    'lib/libblobmsg_json.so.20260213': 'e6a2a2cdf07f453c28f703537c636516e92d17b63ad732ec606b5cd99bd5ef97',
    'usr/lib/libjson-c.so.5': '830799c5682eff7f75800482dabd65a1fe2e925374a19da2a25a2da708d8a153',
    'lib/libgcc_s.so.1': '33a47a54f9d8d901055aa0812dfcb4b1b4630061c9c0052f9b8e267c7279c16c',
    'lib/netifd/dhcp.script': '8e15600155a4562f538ec197b3852c04e7401e91eeb93cc9daedfce85b78ead1',
    'lib/netifd/dhcpv6.script': '7b5208d7bad126359061bc1c2e6e1e75bab40ac9779070b3064ae4bada9d4de9',
    'lib/functions.sh': '9517db82e694624559c41f3773f3f18bf5d3cd1b0ffc41bfb514fa2c08d08062',
    'lib/functions/network.sh': '951c88e158740a885b47ddcf24be9533674cf0f90146afd803d5e7ab186ae7a4',
    'lib/functions/ipv4.sh': '980ca5bc8ec862e510155d8f3a379f2916eb463110c468218085c4cbef3bbe03',
    'lib/netifd/netifd-proto.sh': '40f9c8f282e51697dffbd460d0ad903eb3461a3653c369e2363be6c0a0de8e00',
    'lib/netifd/utils.sh': '994b0dcc610bb42f7b232f0001b4e28bb0598ce45beb3b0dc78f9335b7ca5cc5',
    'usr/share/libubox/jshn.sh': '89fb5871dc9f02e952168da2dd311286d5a2fdd4dd39558557611063129c4fec',
    'usr/bin/jshn': 'faf28b93839de32ae3a25bdf194823b001ec8a0117f24faef1963a9ddc165757',
    'bin/ipcalc.sh': '5e9ba8f0741e69a4c12ee8d889b95624404ec95a5ddba3cd208330aa584ded63',
}
for path, digest in pins.items():
    assert hashlib.sha256((root / path).read_bytes()).hexdigest() == digest, path

v4 = dict(ip='192.0.2.2', subnet='255.255.255.0', mask='24', router='192.0.2.1',
          dns='203.0.113.53', domain='example.test', lease='60', serverid='192.0.2.1')
v6 = dict(DYNAMIC='0', ADDRESSES='2001:db8:1::a/64,600,1200', PREFIXES='2001:db8:2::/56,1200,2400',
          RA_DNS='2001:db8::53', RDNSS='2001:db8::53', RA_ROUTES='::/0,fe80::1,1800,1024')


def cases():
    for event in ('renew', 'bound', 'deconfig'):
        yield 4, event, event, v4, True
    for mask in (0, 1, 8, 24, 30, 31, 32):
        yield 4, f'mask{mask}', 'renew', dict(v4, mask=str(mask), router='198.51.100.1 192.0.2.1',
              CUSTOMROUTES='198.51.100.0/24', ntpsrv='192.0.2.11', timesrv='192.0.2.12',
              ZONE='wan', message='lease ready', hostname='fixture'), True
    for n in (1, 128, 129):
        rows = ' '.join(f'198.51.{i}.0/24 192.0.2.1' for i in range(n))
        yield 4, f'both{n}', 'renew', dict(v4, staticroutes=rows, msstaticroutes=rows), True
    for event in ('bound', 'informed', 'updated', 'rebound', 'ra-updated', 'started', 'stopped', 'unbound'):
        yield 6, event, event, v6, True
    yield 6, 'ra-empty', 'ra-updated', dict(DYNAMIC='0'), True
    yield 6, 'merge', 'updated', dict(v6, RA_DNS='2001:db8::53 2001:db8::54 2001:db8::54',
          RDNSS='2001:db8::53 2001:db8::53', DOMAINS='a.test a.test', RA_DOMAINS='a.test b.test b.test',
          RA_ADDRESSES='2001:db8:1::a/32,1,1 2001:db8:1::b/64,40,50', ZONE='guest'), True
    yield 6, 'no-sources', 'updated', dict(v6, ADDRESSES='', PREFIXES='', USERPREFIX='2001:db8:3::/56'), True
    for n, sources in [(1,2), (4,2), (16,2), (16,4), (32,4), (64,1)]:
        for kind in ('all', 'mixed', 'no-filter'):
            rows = ' '.join('2001:db8:%x::/64,%s,1800,1024' % (
                i//2 if kind == 'mixed' else i, '' if kind == 'mixed' and i % 2 else 'fe80::1')
                for i in range(n))
            src = ' '.join(f'2001:db8:{i+2}::/56,1200,2400' for i in range(sources - 1))
            yield 6, f'{kind}-{n}x{sources}', 'updated', dict(v6, PREFIXES=src, RA_ROUTES=rows,
                  NOSOURCEFILTER=str(int(kind == 'no-filter'))), True
    iaid = hashlib.md5(b'fixture0', usedforsecurity=False).hexdigest()[:8]
    for label, kwargs in [
        ('class', dict(PREFIXES=v6['PREFIXES']+',class='+iaid)),
        ('other-class', dict(PREFIXES=v6['PREFIXES']+',class=00000000')),
        ('extend', dict(PREFIXES='', EXTENDPREFIX='1', RA_ROUTES='2001:db8:1::/64,,60,0')),
        ('nd', dict(RA_MTU='1480', RA_HOPLIMIT='72', RA_REACHABLE='12', RA_RETRANSMIT='8')),
        ('fake', dict(FAKE_ROUTES='1', SERVER='fe80::2', RA_ROUTES='', RA_DNS='')),
    ]:
        yield 6, label, 'bound', dict(v6, **kwargs), label in ('class', 'other-class')


def variant(script, family):
    # Source only in the existing command substitution, so script-local
    # exits cannot end the hook. Do not patch the shared functions library.
    if family == 4:
        return script.replace('ipcalc "', 'lease_calc "').replace('setup_interface ()', '''
lease_calc() {
    set -- $(. "$LAB/calc")
    [ $? -eq 0 ] && export -- "$@"
}
setup_interface ()''')
    key = 'network_generate_iface_iaid iaid "$device"'
    script = script.replace(key, 'case "$PREFIXES" in *,class=*) ' + key + ' ;; esac')
    start = script.index('\t\tfor xentry in $RA_ROUTES; do')
    end = script.index('\n\t\tdone', start) + len('\n\t\tdone')
    # Preserve the last xentry value, visible outside the function.
    before = script.index('\tfor entry in $RA_ROUTES; do')
    return script[:before] + '''
    local direct=" "
    for xentry in $RA_ROUTES; do
        local xprefix="${xentry%%,*}"
        xentry="${xentry#*,}"
        local xgw="${xentry%%,*}"
        [ -n "$xgw" ] || direct="$direct$xprefix "
    done
''' + script[before:start] + '''
        case "$direct" in *" $addr/$mask "*) duplicate=1 ;; esac''' + script[end:]

def run(argv, **kwargs):
    return subprocess.run(argv, capture_output=True, timeout=60, **kwargs)


def replay(lab, family, event, fields, fast):
    for name in ('cat', 'cut', 'md5sum', 'jshn', 'ipcalc.sh', 'basename'):
        helper = lab / name
        command = {'jshn':'"$R/usr/bin/jshn"', 'ipcalc.sh':'"$R/bin/busybox" sh "$R/bin/ipcalc.sh"'}.get(
            name, f'"$R/bin/busybox" {name}')
        helper.write_text(f'#!/bin/sh\necho {name} >>"$LAB/calls"\nexec "$Q" -L "$R" {command} "$@"\n')
        helper.chmod(0o700)
    calc = (root/'bin/ipcalc.sh').read_text()
    (lab/'calc').write_text(calc.replace('PROG="$(basename "$0")"', 'PROG="${0##*/}"'))
    hook = 'dhcp' if family == 4 else 'dhcpv6'
    script = (root / f'lib/netifd/{hook}.script').read_text().split('# user rules')[0]
    # Run only with synthetic file paths, no dynamic protocol handlers,
    # no user scripts and a recording boundary in place of the ubus client.
    script = script.replace('/proc/', '$LAB/proc/').replace('/lib/netifd/proto/', '$LAB/empty/')
    prefix = r'''ubus() {
    [ "$#" = 4 ] && [ "$1 $2 $3" = "call network.interface notify_proto" ] || exit 17
    printf '%s\n' "$4"
}
'''
    observer = r'''
printf '%s\n' "$RDNSS" "$DOMAINS" "$ADDRESSES" "$PREFIXES" "$RA_ROUTES" "$ZONE" \
    "$COUNT" "$IP" "$NETWORK" "$NETMASK" "$BROADCAST" "$xentry" "$iaid" "$class" >"$LAB/observer"
exit 0
'''
    (lab/'hook').write_text(prefix + (variant(script, family) if fast else script) + observer)
    for k in ('conf', 'neigh'):
        d = lab / f'proc/sys/net/ipv6/{k}/fixture0'
        d.mkdir(parents=True)
        if k == 'conf':
            (d/'hop_limit').write_text('64\n')
    args = [event] if family == 4 else ['fixture0',event]
    trace = lab/'trace'
    env = dict(PATH=str(lab), Q=q, R=str(root), LAB=str(lab), INTERFACE='wan' if family==4 else 'wan6', **fields)
    assert fields.get('DYNAMIC', '0') == '0' and 'ip6rd' not in fields
    (lab/'calls').write_text('')
    p = run([q, '-L', root, '-d', 'strace', '-D', trace, root/'bin/busybox', 'sh', lab/'hook', *args],
            cwd=lab, env=env)
    assert not p.returncode and not p.stderr, (p.returncode,p.stderr[:500])
    state = {str(s.relative_to(lab)):s.read_bytes() for s in (lab/'proc').rglob('*') if s.is_file()}
    state['observer'] = (lab/'observer').read_bytes()
    calls = collections.Counter((lab/'calls').read_text().splitlines())
    trace = trace.read_text()
    assert calls['jshn'] == len(p.stdout.splitlines())
    return p.stdout, state, (sum(calls.values()), trace.count(' clone('), trace.count(' execve('))


def compare(family, label, event, fields, expected, raw):
    reference = run([q, '-L',root,oracle],input=raw,check=True).stdout
    args = [str(family),event,'fixture0','wan' if family==4 else 'wan6'] + [f'{k}={v}' for k,v in fields.items()]
    for exe in [[host],[q,arm]]:
        result = run(exe+args)
        if not expected:
            assert (result.returncode,result.stdout)==(2,b''), (label,exe,'decline')
        else:
            assert not result.returncode and result.stdout == reference, (family,label,exe,
                len(reference), len(result.stdout), result.stderr[:100],
                next((i for i,(a,b) in enumerate(zip(result.stdout, reference)) if a!=b),None))
    return reference


out=csv.writer(sys.stdout,lineterminator='\n')
out.writerow('family case event messages helpers0 helpers1 clone0 clone1 exec0 exec1 json_bytes wire_bytes plan wire_sha256'.split())
for family, label, event, fields, expected in cases():
    with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b:
        raw,state,x = replay(Path(a),family,event,fields,False)
        new,post,y = replay(Path(b),family,event,fields,True)
        assert raw == new and state == post, (family,label,raw[:100],new[:100],state,post)
        msgs=[json.loads(s) for s in raw.splitlines()]
        assert len(msgs)==(0 if label=='ra-empty' else 2 if event=='bound' and family==6 else 1)
        if label == 'both129':
            assert len(msgs[-1]['routes'])==257
        if label == 'all-32x4':
            assert len(msgs[-1]['routes6'])==128
        if label == 'nd':
            assert state['proc/sys/net/ipv6/conf/fixture0/hop_limit']==b'72\n'
        wire=compare(family,label,event,fields,expected,raw)
        out.writerow([family,label,event,len(msgs),*(v for pair in zip(x,y) for v in pair),
                      len(raw),len(wire),'match' if expected else 'decline',hashlib.sha256(wire).hexdigest()])
        sys.stdout.flush()

# Negative controls exercise the plan only: unsupported contexts cannot reach
# the first withdrawal even when the problem appears in the second message.
for bad in (dict(DYNAMIC='1'),dict(PREFIXES=v6['PREFIXES']+',class=abc'),dict(OBSERVERS='yes'),dict(RA_ROUTES='::/0,fe80::a,30,'),
            dict(PREFIXES='2001:db8::/129,1,1'),dict(RDNSS='x'*17000),
            dict(ADDRESSES='2001:db8::1/64,0,2147483648'),dict(RA_ROUTES=(v6['RA_ROUTES']+' ')*161)):
    compare(6,'guard','bound',dict(v6,**bad),False,b'')
