#!/usr/bin/env python3
"""Offline checks on Oracle U3, D5 and D6. No host access or live processes."""
from collections import Counter
import csv
import hashlib
import json
import math
from pathlib import Path


if not __debug__:
    raise RuntimeError('Run without -O')
D = Path(__file__).resolve().parents[2] / 'docs/reviews/ax3000t-night-20261213'
with (D / 'artifacts.csv').open() as file:
    artifacts = list(csv.DictReader(file))
ids = {(r['target'], r['name']): r['sha256'] for r in artifacts}
marked = next(r['sha256'] for r in artifacts if r['source'] == 'wanT' and r['name'] == 'dhcp.script')
vid = lambda name: ids['A53', name]
mid = lambda name: ids['aarch64-unknown-linux-musl', name]
DNS = {'T': '097a9e21a2ca479cf5add1725e672d48179e7973eea836d030eafbea588cab87',
       'V': vid('/usr/sbin/dnsmasq'), 'H': mid('frozen'), 'M': mid('bin/dnsmasq-rs')}
files = {}
for entry in map(json.loads, (D / 'cycles.jsonl').read_text().splitlines()):
    name = entry['run']
    assert name not in files
    files[name] = entry


def read(name, rc=0):
    row = files.pop(name)
    assert row.get('rc') == rc, name
    return row['data']


def objects(missing):
    names = 'dhcp file iwinfo log luci luci-rpc network network.device network.interface network.rrdns network.wireless rc rpc-sys session uci'.split()
    if missing:
        names.remove('log')
    payload = ''.join(n + '\n' for n in names).encode()
    return [[hashlib.sha256(payload).hexdigest(), str(len(names))]]


def check_bus(v):
    names = ['netifd', 'odhcpd', 'rpcd', 'logd', 'ubusd']
    sha = [vid(('/usr' if n == 'odhcpd' else '') + '/sbin/' + n) if v == 'V' else mid('bin/' + n + '-rs') for n in names]
    pilot = read('u3' + v, 1)
    assert pilot['cmp'] == 1 and len(pilot['steps']) == 4
    for tag, n in [('normal'+v, 32), ('trace'+v+'0', 2), ('trace'+v+'1', 2), ('mask'+v, 1), ('cycle'+v, 23)]:
        timed = tag.startswith('cycle')
        denied = timed or tag.startswith('mask')
        run = read(tag, 124 if timed else 0)
        if not timed:
            assert run['modes'] == (['drwx------'] if denied else ['drwxr-xr-x']) * 2
        steps = run['steps']
        assert [s['step'] for s in steps] == list(range(-2, n + 1))
        assert len({s['proc'][-1][0] for s in steps}) == n + 1
        for x in range(4):
            assert len({s['proc'][x][0] for s in steps}) == 1
        for s in steps:
            reconnect = s['step'] > 0
            lost = int(denied and reconnect)
            assert [p[1] for p in s['proc']] == sha
            assert [p[2] for p in s['proc']] == [10, 13 + int(reconnect and not tag.endswith('1')), 8, 7, 12-lost]
            assert s['objects'] == objects(lost) and s['missed'] == [lost, lost]
            if timed and s['step'] == n:
                assert s['ms'] is None and not s['status']
            else:
                assert s['status'] == [[0, 0, 0, lost]] and s['ms'] > 0
        if tag.startswith('normal'):
            assert [s['step'] for s in steps if s['ms'] >= 8000] == [8,16,24,32]
            print('U3', v, len(steps)-3, 'reconnects, elapsed ms', sum(s['ms'] for s in steps[3:]))
    for name, events in [('sub'+v+'0', []), ('sub'+v+'1', ['down', 'down', 'update']),
                         ('pool'+v, ['down', 'dump', 'down', 'dump', 'update', 'dump'])]:
        steps = read(name)
        assert [s['step'] for s in steps] == list(range(5))
        for s in steps:
            assert s['state'] == [['down','false'], ['up','true']]
            assert s['ids'] == [sha[-1], sha[0]] + ([sha[1]] if events else [])
            assert s['peers'] == int(bool(events)) and s['events'] == events
    for prefix in ['', 'repeat/']:
        slow = read(prefix+'slow'+v)
        assert slow['ids'] == [sha[-1]] and [s['mode'] for s in slow['stages']] == ['fast','paused']
        for s in slow['stages']:
            assert s['before'] == [[8]] and s['after'] == [[8,526519]]
            assert s['seen'] == [[i,8224+len(str(i))] for i in range(1,65)]
            assert [x[0] for x in s['active']] == list(range(8,65,8))
            if s['mode'] == 'paused':
                assert all(x[1] == 0 for x in s['active'])


def check_lease(v):
    for name in ['lease'+v] + {'V':['pilotV'], 'T':['fixedT']}.get(v, []):
        run = read(name)
        script = marked if name == 'leaseT' else vid('/lib/netifd/dhcp.script')
        phases = ['first','hup'] + ([] if name == 'pilotV' else ['renewed'])
        assert run['lifetime'] == [120] * (len(phases)-1)
        assert run['generations'] == 4 and [s[0] for s in run['samples']] == phases
        assert run['ids'] == [DNS[v], mid('bin/ubusd-rs'), mid('events/netifd-rs'), script] + [vid('/bin/busybox'), DNS[v]] * len(phases)
        for label, _, ack, *rest in run['samples']:
            assert int(ack) == 1 + (label == 'renewed') and rest == ['1'] * 5
        if len(phases) == 3:
            assert float(run['samples'][2][1]) - float(run['samples'][1][1]) >= 63


def check_dns(v):
    order = Counter()
    latency, switch, waits = [], [], []
    if v != 'T':
        assert not read('d5first/d5'+v, 125)
    for prefix in ['', 'dnsrun/']:
        stages = read(prefix+'warm'+v) + read(prefix+'ptr'+v)
        modes = (['off', 'warm-off'] if v == 'T' else ['warm-off', 'warm-on']) + [f'ptr{x}' for x in range(12)]
        if v != 'T':
            stages += read(prefix+'second'+v)
            modes += ['off','on','drop0','drop1','dump']
        assert [s['mode'] for s in stages] == modes
        for s in stages:
            mode, q, up = s['mode'], s['ask'], s['up']
            assert s['sha'] == DNS[v] and s['stop'][0:2] == [mode,'0'] and int(s['stop'][2]) < 2_000_000
            assert [r[0] for r in q] == list(range(1,len(q)+1))
            for r in q:
                assert r[4] != 'error'
                if r[4] != 'timeout':
                    assert 0 < r[6] < 1_000_000
                    latency.append(r[6])
                else:
                    assert r[1] == 'switch' and mode == 'warm-off' and r[6] >= 1_500_000
                    waits.append(r[6])
            if mode.startswith('ptr'):
                assert len(q) == 5 and len(up) == 1 and q[0][4] == 'abc'
                assert [x[2] for x in q] == ['udp','tcp','udp','tcp','udp']
                assert all(sorted(x[4]) == list('abc') and x[7] == 1 for x in q)
                assert len({x[4] for x in q[1:]}) == 1
                order[q[1][4]] += 1
            elif mode in ('on', 'off'):
                on = mode == 'on'
                assert len(q) == 18 and [u[0] for u in up] == ([1,3,5,10,14,15,16] if on else [1,3,5,13,14,15])
                assert [r[4] for r in q[:4]] == ['1']*4 and all(r[5] == 3 for r in q[:9])
                assert [r[4] for r in q[9::3]] == [r[4] for r in q[10::3]] == ['1','2','2']
                assert [r[5] for r in q[9::3]] == ([1,2,1] if on else [1,3,2])
                assert [r[5] for r in q[10::3]] == [r[5] for r in q[11::3]] == [1,3,2]
                assert all(sorted(r[4]) == list('abc') for r in q if r[1] == 'ptr')
                assert [r[3]//1000 for r in q[9:]] == [2]*3+[3]*3+[4]*3
            elif mode.startswith('warm'):
                assert [r[1] for r in q] == ['prime','switch','switch','switch','recovered']
                assert q[0][4] == q[4][4] == '1'
                if mode == 'warm-on':
                    assert [r[4] for r in q[1:4]] == ['2','1','1']
                    assert [[u[2], u[4]] for u in up if u[0] == 2] == [[0,1],[1,0]]
                    switch.append(q[1][6])
                else:
                    assert [r[4] for r in q[1:4]] == ['timeout'] * 3
                    assert [[u[2], u[4]] for u in up if u[0] in (2,3,4)] == [[0,1]]*3
            elif mode.startswith('drop'):
                assert len(q) == 4 and [r[4] for r in q] == ['2' if mode == 'drop0' else '1','1','1','1']
            else:
                assert mode == 'dump' and not up and len(q) == 385 and s['fifo'] == [[4096,4096,461]]
                assert all(r[4] == '10' and r[5] == 0 for r in q)
    latency.sort()
    assert len(waits) == 6 and len(latency) == (160 if v == 'T' else 992)
    assert len(order) == {'T': 5, 'V': 6, 'H': 1, 'M': 1}[v]
    if v in 'HM':
        assert order == {'bac': 24}
    print('D5/D6', v, 'PTR', dict(sorted(order.items())), 'switch us', switch, 'timeouts', len(waits),
          'answers', len(latency), 'p50/95/99/max us', [latency[math.ceil(len(latency)*p/100)-1] for p in (50,95,99,100)])


for variant in 'VM':
    check_bus(variant)
assert read('traceM')['steps'][-1]['status'] == [[0,0,0,1]]
evidence = read('syscalls', None)
assert evidence.pop('elf') == {DNS[v]: 'DYN' if v in 'TV' else 'EXEC' for v in 'TVHM'}
assert evidence == dict(denied=19, syslog=[[0,0,1],[0,1,0],[1,0,1],[1,1,0]], blocked={'V':2,'M':2})
for variant in 'TVHM':
    check_dns(variant)
    check_lease(variant)
assert not files, list(files)
print('U3 D5 D6 OK')
