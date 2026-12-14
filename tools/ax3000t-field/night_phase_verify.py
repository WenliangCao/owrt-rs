"""Recompute K5 from anonymised rows, or export private, hash-checked windows."""

from collections import defaultdict
import csv
import hashlib
import json
from pathlib import Path
import re
import sys

D = Path(__file__).resolve().parents[2]/'docs/reviews/ax3000t-night-20261213'
OUT = D/'phase.jsonl'
PROTO = 'b7b508de01b16d4c148c794e425fe6564b4334e81a5f9ae8a1bdf1622aac3bf5'
TIMES = [2, 4, 6, 10, 12, 14, 16, 18, 22]
COUNTS = [1, 16, 1, 7, 10, 8, 23, 7, 12, 16, 16, 12]
FIELDS = 'ia slaac dhcp_reply applied kernel ready ra_match ia_match auto'.split()
END = 'distinct defaults keys sources same up metrics tcp'.split()


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def trace(path):
    """Keep successful callback execs and same-process shell fallback only."""
    pending = {}
    callbacks = {}
    for line in path.read_text().splitlines():
        pid, when, call = line.split(maxsplit=2)
        if '<unfinished ...>' in call:
            pending[pid] = (when, call.split(' <unfinished')[0])
            continue
        if call.startswith('<... execve resumed>'):
            when, prefix = pending.pop(pid)
            call = prefix + call.removeprefix('<... execve resumed>')
        if not call.endswith('= 0'):
            continue
        hook = '"/lib/netifd/dhcpv6.script"'
        if call.startswith(f'execve({hook}, [{hook}, '):
            action = re.search(r'"trial0", "([a-z-]+)"', call)[1]
            callbacks[pid] = [float(when), action, False]
        if call.startswith(f'execve("/bin/sh", ["/bin/sh", {hook}, '):
            assert f'"trial0", "{callbacks[pid][1]}"' in call
            callbacks[pid][2] = True
    start = min(t for t, *_ in callbacks.values())
    return [[round((t-start)*1000), action, shell] for t, action, shell in sorted(callbacks.values())]


def export(base):
    for n, expected in enumerate(COUNTS, 1):
        folder = base/f'phase{n:02}'
        files = sorted(folder.glob('*.data'))
        assert len(files) == expected, folder
        hashes = {name: value for value, name in map(str.split, (folder/'hashes').read_text().splitlines())}
        for name, value in hashes.items():
            if '/' not in name and name not in ('ns', 'limit'):
                assert digest(folder/name) == value, (folder, name)
        log = (folder/'journal').read_text().splitlines()
        assert len(log) == 2*expected
        controller = 2 if (folder/'controller').exists() else int(log[-1].split()[1])
        for i, path in enumerate(files):
            start, end = log[i*2:i*2+2]
            assert start.split()[0] == end.split()[0] == path.stem and 'huacnlee/cargo' in start
            seq, variant, profile = path.stem.split('-')
            assert int(seq) == i+1
            row = dict(batch=n, run=i+1, variant=variant, profile=profile, rc=int(end.split()[1]),
                       controller=controller, data=hashes[path.name], err=hashes[path.stem+'.err'])
            if i == 0:
                row.update(plan=digest(folder/'plan'), journal=digest(folder/'journal'),
                           manifest=digest(folder/'hashes'), fixture=hashes['night_phase.py'],
                           setup=hashes['setup.sh'])
            if row['rc']:
                assert not path.stat().st_size and 'got 2' in path.with_suffix('.err').read_text()
                yield row
                continue
            raw = json.loads(path.read_text())
            assert raw['profile'] == profile.removeprefix('trace') and raw['variant'] == variant
            pts = raw['points']
            assert [p['s'] for p in pts] == TIMES
            row.update({k: raw[k] for k in ('hashes', 'link', 'dad', 'gap_ms', 'server_ms', 'events',
                        'callbacks', 'change', 'hup', 'holdoff', 'ra', 'exit', 'gone') if k in raw})
            row['points'] = [[p.get(k) for k in FIELDS] for p in pts]
            row['end'] = {k: pts[-1][k] for k in END}
            row['lag'] = max(p['end'] - p['s']*1000 for p in pts)
            if 'tcp' in raw:
                tcp = raw['tcp']
                row['tcp_n'] = len(tcp)
                row['tcp_gap'] = max(b[0]-a[0] for a, b in zip(tcp, tcp[1:]))
                row['tcp'] = [r for j, r in enumerate(tcp) if not j or tcp[j-1][1:] != r[1:]]
                row['fail'] = [r for r in tcp if r[1] != 'ok' and r[0] > 7000] if n == 6 else []
            if n == 8:
                row['trace'] = hashes[path.stem+'.trace']
                row['exec'] = trace(path.with_suffix('.trace'))
            yield row


def point(row, second):
    return dict(zip(FIELDS, row['points'][TIMES.index(second)], strict=True))


def verify(rows):
    with (D/'artifacts.csv').open() as file:
        hashes = {(r['source'], r['name']): r['sha256'] for r in csv.DictReader(file)}
    assert [(r['batch'], r['run']) for r in rows] == [
        (b, j+1) for b, count in enumerate(COUNTS, 1) for j in range(count)]
    stats = defaultdict(list)
    for r in rows:
        n, v, profile = r['batch'], r['variant'], r['profile']
        assert r['controller'] == {2: 2, 3: 1, 4: 2}.get(n, 0)
        assert r['rc'] == int(n == 3)
        if n == 3:
            assert r['data'] == hashlib.sha256(b'').hexdigest()
            continue
        assert v in {'R', 'D', 'M', 'V', 'H', 'E', 'B'}
        expect = dict(net=hashes['v0.4.1', '/sbin/netifd'] if v in 'RD' else
                      hashes['6254af6a', 'bin/netifd-rs' if v == 'M' else 'events/netifd-rs'],
                      bus=hashes['v0.4.1', '/sbin/ubusd'] if v == 'R' else hashes['6254af6a', 'bin/ubusd-rs'],
                      hook=hashes['wanE', 'dhcpv6.script'] if v in 'EB' else hashes['v0.4.1', '/lib/netifd/dhcpv6.script'],
                      server=hashes['v0.4.1', '/usr/sbin/odhcpd'],
                      client=hashes['6254af6a', 'bin/odhcp6c-rs'] if v in 'HB' else hashes['v0.4.1', '/usr/sbin/odhcp6c'])
        if 'proto' in profile:
            expect['proto'] = PROTO
            assert r['gone'] is True and not r['callbacks']
        else:
            assert r['exit'] == 0
        assert expect == r['hashes'], (n, r['run'], 'artifact mismatch')
        assert r['gap_ms'] <= 250 and r['lag'] <= 250 and len(r['points']) == len(TIMES)
        last = point(r, 22)
        ia, slaac = int(not profile.endswith('slaac')), int(not profile.endswith('ia'))
        count = ia + slaac
        assert last['ia'] == last['ia_match'] == ia
        assert last['slaac'] == last['ra_match'] == slaac
        assert last['applied'] == last['kernel'] == last['ready'] == count
        assert last['auto'] == (None if n == 1 else 'ok')
        assert r['end'] == dict(distinct=count, defaults=count, keys=count, sources=count,
                                same=True, up=True, metrics=[512]*count, tcp=['ok']*count)
        if n == 8:
            actions = r['exec']
            assert [x[1] for x in actions[:4]] == ['started', 'bound', 'unbound', 'bound']
            assert actions[3][2] is profile.endswith('stock')
            if not profile.endswith('stock'):
                assert not any(x[2] for x in actions)
        if n == 6:
            assert r['change'][1] == int(profile == 'steady') and 8000 <= r['change'][0] < 8300
            assert all(x[1:] == ['101', 2, 2, 0] for x in r['fail'])
            assert (4 <= len(r['fail']) <= 7) if profile == 'steady' else len(r['fail']) <= 2
        if n in (2, 7) and profile == 'early':
            assert [point(r, s)['auto'] for s in (10, 12, 14)] == ['ok', '101', 'ok']
        if profile == 'lateslaac':
            assert point(r, 10)['slaac'] == 1 and point(r, 10)['applied'] == 0
            assert 12900 < next(t for t, a, *_ in r['callbacks'] if a == 'ra-updated') < 13200
        if 'tcp' not in r:
            continue
        assert r['tcp_n'] <= 115 and r['tcp_gap'] <= 333
        first = next(t for t, rc, *_ in r['tcp'] if rc == 'ok')
        loss = any(rc != 'ok' and t > first for t, rc, *_ in r['tcp'])
        early_ra = any(action == 'ra-updated' and t < 10000 for t, action, *_ in r['callbacks'])
        adverts = next(x[3] for x in reversed(r['events']) if x[0] < 6000)
        if n in (11, 12):
            options = [[3, 5400]] if profile == 'nodns' else [[3, 5400], [25, 5400]]
            assert len(r['ra']) == r['events'][-1][3]
            assert all(rec[1:] == [192, 1800, options] for rec in r['ra'])
        if n == 12:
            assert adverts == (1 if r['run'] == 1 else 2)
            earlier = v in 'RVE' and adverts == 2
            assert (first < 7000) == loss == earlier
            assert point(r, 10)['ia_match'] == 0 and point(r, 10)['ra_match'] == int(earlier)
            if earlier:
                assert any(t > first and x == ['101', 2, 2, 0] for t, *x in r['tcp'])
        if n >= 9:
            assert last['dhcp_reply'] == (1 if profile == 'unmanaged' else 2)
            if profile in ('managed', 'default'):
                assert adverts == 2 and (v == 'V') == early_ra == (first < 7000) == loss
                assert point(r, 10)['ra_match'] == int(v == 'V') and point(r, 10)['ia_match'] == 0
            if profile == 'unmanaged':
                assert first < 7000 and not loss
            if profile in ('single', 'nodns', 'keep'):
                assert not early_ra
            if profile == 'zero':
                assert early_ra and first < 7000
        stats[n, profile, v, adverts].append((first, early_ra, loss))
    print('P profile variant RA<6s windows RA-hook<10s TCP<10s later-loss first-ms-range')
    for (n, profile, v, adverts), group in sorted(stats.items()):
        first, ra, loss = zip(*group)
        print(n, profile, v, adverts, len(group), '-' if 'proto' in profile else sum(ra), sum(t < 10000 for t in first),
              sum(loss), f'{min(first)}..{max(first)}')
    print('K5', len(rows), 'attempts,', sum(not r['rc'] for r in rows), 'complete, 1 fixture rejection')


if __name__ == '__main__':
    if not __debug__:
        raise SystemExit('run without -O')
    if len(sys.argv) == 1:
        verify([json.loads(line) for line in OUT.read_text().splitlines()])
    elif len(sys.argv) == 3 and sys.argv[1] == '--export':
        rows = list(export(Path(sys.argv[2])))
        verify(rows)
        OUT.write_text(''.join(json.dumps(r, separators=(',', ':')) + '\n' for r in rows))
    else:
        raise SystemExit('usage: night_phase_verify.py [--export PRIVATE_ROOT]')
