"""Offline integrity and independent calculations. Requires Python 3.10+."""
import csv
import hashlib
import json
import math
import statistics
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from night_blocks import schedule
from night_x4 import audit

ROOT = Path(__file__).resolve().parents[2]
D = ROOT / 'docs/reviews/ax3000t-night-20261213'


def rows(name):
    with (D / (name + '.csv')).open() as f:
        return list(csv.DictReader(f))


def distribution(label, samples):
    s = sorted(samples)
    print(label, len(s), 'p50/95/99', *(s[math.ceil(q*len(s))-1] for q in (.5, .95, .99)), 'max', s[-1])


def main():
    if not __debug__:
        sys.exit('Enable assertions')
    for line in (D / 'SHA256SUMS').read_text().splitlines():
        digest, path = line.split('  ')
        assert hashlib.sha256((ROOT / path).read_bytes()).hexdigest() == digest, path
    assert [r['id'] for r in rows('coverage')][:19] == [f'{i:02}' for i in range(1, 20)]
    board = rows('board')

    def values(run, metric):
        return [r['values'] for r in board if r['run'] == run and r['metric'] == metric]

    for v in 'VM':
        s = [x.split() for x in values('s4'+v, 's4')]
        assert s[1][1] == str(int(v == 'V')) and s[3][2:4] == ['0', 'edit']
        digest = [x.split() for x in values('reload'+v, 'digest')][-3:]
        assert [x[1] for x in digest] == ['2', '0', '0'] and len({x[2] for x in digest}) == 1
        assert values('bus'+v, 'delivered') == ['before', 'idle', 'after', 'again']
    for v in 'VHM':
        assert values('chain'+v, 'queries') == ['1 0', '1 0', '2 0', '2 1', '3 1']
        assert len(values('names'+v, 'lookup')) == 24
        times = [int(x.split()[-1]) for x in values('chain'+v, 'answer')]
        assert len(times) == 60 and max(times) < 1000000
        distribution('chain '+v+' us', times)
    assert rows('wan-board') == rows('wan-host')
    assert len(values('wanT', 'shell-path')) == 1
    assert values('dualM', 'overlap') == values('dualE', 'overlap')
    pair = [list(r.values())[1:] for r in rows('pair')]
    assert len(pair) == 20 and pair[:10] == pair[10:]
    assert all(r['unchanged_'+field] == '1' for r in rows('check')
               for field in ('boot', 'config', 'mounts', 'release', 'radio'))
    assert len(rows('windows')) == 83 and all(r['result'].endswith('clean') for r in rows('windows'))
    artifacts = {r['name']: r['sha256'] for r in rows('artifacts') if r['source'] != 'wanT'}
    for prefix in ('nat', 'long', 'combo'):
        expected = 'renew 1 1' if prefix == 'nat' else 'renew 2 1'
        for i, side in enumerate('VHBEV' if prefix == 'combo' else 'VHEV'):
            events = [r for r in rows('follow') if r['run'] == prefix+str(i)+side]
            assert [r['values'] for r in events if r['metric'] == 'lease'] == ['first 1 1', expected]
            assert sum(r['metric'] == 'lookup' for r in events) == 2
            ids = [r['values'] for r in events if r['metric'] == 'sha256']
            scripts = '' if side in 'BE' else '/lib/netifd/'
            assert ids[2:5] == [artifacts['events/netifd-rs'], artifacts[scripts+'dhcp.script'],
                                artifacts[scripts+'dhcpv6.script']]
            assert ids[5:] == [artifacts['bin/udhcpc-rs' if side in 'BH' else '/bin/busybox']]*2
    for side, binary in [('V', 'before28'), ('M', 'after28')]:
        group = [r for r in rows('large') if r['side'] == side]
        assert [r['stage'] for r in group] == 'first same tail reverse drift clear restore'.split()
        assert all(r['sha256'] == artifacts[binary] for r in group)
        assert [int(r['entries']) for r in group] == [128]*5 + [0, 128]
        assert [int(r['bytes']) for r in group] == [2854]*5 + [0, 2854]
        assert [a['inode'] == b['inode'] for a,b in zip(group, group[1:])] == [True]+[False]*5
    versions = {r['run']: r for r in rows('runs')}
    assert len(versions) == 48
    samples = rows('meter')
    assert len(samples) == 1920
    blocks = rows('blocks')
    assert len(blocks) == 12
    for k, phase, n, order, i, side in schedule():
        v = versions[k]
        assert v['bus_sha256'] == artifacts['/sbin/ubusd']
        assert v['log_sha256'] == artifacts['/sbin/logd' if side == 'V' else 'bin/logd-rs']
        assert v['unregister'] == '1' and v['samples'] == '40'
        data = [r for r in samples if r['run'] == k]
        assert len(data) == 40
        for j, r in enumerate(data):
            assert (r['side'], int(r['full']), int(r['index']), int(r['lines'])) == (side, j//20, j%20, 92 if j>=20 else 1)
        b, = [r for r in blocks if r['phase'] == phase and int(r['block']) == n]
        assert b['order'] == order and float(b[f'v{i+1}']) == statistics.mean(int(r['us']) for r in data[20:])
    subprocess.run([sys.executable, '-IB', Path(__file__).with_name('analyze.py'), 'blocks', D/'blocks.csv', '500', '1'], check=True)
    first, last = [list(map(int, r['counts'].split())) for r in rows('leases')]
    assert last[1]-first[1] == last[3]-first[3] == len(rows('intervals')) == 60
    for k in ('V1', 'V2', 'cool', 'end', 'final'):
        j = json.loads((D/(k+'.json')).read_text())
        t = j['seconds']
        assert math.isclose(j['busy_ms_s'], sum(j['cpu_ticks']['cpu'].values()) * 10 / t)
        print(k, t, 'busy ms/s', round(j['busy_ms_s'], 3), 'wan drops/s', round(j['counters']['wan_rx_dropped']/t, 3))
        for name in ('udhcpc', 'odhcp6c', 'hostapd', 'napi-wifi', 'netifd', 'odhcpd'):
            q = j['stable_only'][name]
            print(name, 'direct/waited ms/s', *(round(q[m]*10/t, 4) for m in ('cpu_ticks', 'waited_ticks_not_added')))
    health = rows('health')
    for kind in ('lan', 'dns', 'luci', 'v4', 'v6'):
        a = [r for r in health if r['kind'] == kind]
        assert all(x['ok'] == '1' for x in a)
        stride = 1 if kind == 'lan' else 6
        assert [int(x['slot']) for x in a] == list(range(0, int(health[-1]['slot'])+1, stride))
        distribution(kind+' ms', [float(x['ms']) for x in a])
        print('max sample gap s', round(max(float(y['elapsed_s'])-float(x['elapsed_s']) for x,y in zip(a,a[1:])), 3))
    for script in ('night_jobs_verify.py', 'night_ring.py', 'night_cycles_verify.py', 'night_config.py', 'night_rebind.py', 'night_phase_verify.py', 'night_cycles_stale_verify.py'):
        subprocess.run([sys.executable, '-IB', Path(__file__).with_name(script)], check=True)
    audit(D)
    import night_r1
    night_r1.audit()
    print('OK')


if __name__ == '__main__':
    main()
