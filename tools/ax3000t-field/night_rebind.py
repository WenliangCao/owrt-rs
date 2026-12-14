"""K6. Export a small, synthetic-only subset and replay the acceptance checks."""
import csv
from datetime import datetime
import json
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[2]
D = ROOT/'docs/reviews/ax3000t-night-20261213'


def extract(lines):
    runs = []
    run = None
    for line in lines:
        words = line.split()
        if not words:
            continue
        key = words[0]
        if key in ('variant', 'selector'):
            assert run is None and re.fullmatch(r'[VHEBS](-(stop|pool|old|active|link|quick))?', words[1])
            run = dict(side=words[1], utc=words[2], hashes=[])
            if key == 'variant':
                run.update(servers=[], sample={}, resolved={}, link={}, active={})
            else:
                run.update(steps=[], refusals=[])
        elif key == 'complete':
            assert run['side'] == words[1]
            run['end_utc'] = words[2]
            runs.append(run)
            run = None
        elif run is not None:
            if key == 'server':
                run['servers'].append([int(words[1]),words[2]])
            elif re.fullmatch('[0-9a-f]{64}', key):
                run['hashes'].append(key)
            elif key in ('sample','resolved','link','active'):
                phase = words[1]
                assert phase not in run[key]
                if key == 'sample':
                    run[key][phase] = [float(words[2]),*map(int,words[3:])]
                else:
                    run[key][phase] = list(map(int,words[2:]))
            elif key == 'absent':
                run.setdefault('absent', []).append([words[1], *map(int, words[2:-1]), words[-1]])
            elif key == 'replaced':
                run.setdefault('replaced', []).append(words[1])
            elif key in ('residual', 'callbacks', 'probe', 'execs', 'lifetimes'):
                assert key not in run
                run[key] = list(map(int,words[1:]))
            elif key == 'status':
                run['steps'].append([*words[1:3], *map(int, words[3:])])
            elif 'notify_proto' in line and 'Permission denied' in line:
                run['refusals'].append([len(run['steps']), 'notify'])
            elif 'DHCP publication failed' in line:
                run['refusals'].append([len(run['steps']), 'publish'])
    assert run is None
    return runs


def elapsed(run):
    def stamp(key):
        return datetime.strptime(run[key], '%Y-%m-%dT%H:%M:%SZ')
    return (stamp('end_utc') - stamp('utc')).total_seconds()


def verify(run, artifacts, pilot=False):
    tag = run['side']
    side = tag[0]
    old = tag.endswith('-old')
    probe = old or tag.endswith('-pool')
    early = probe or tag.endswith('-stop')
    native_client = side in 'HB'
    native_hook = side in 'EB'
    dst = 2 if native_client else 1
    first = int(dst==1)
    second = int(dst==2)
    assert run['servers'] == [[n,artifacts['/usr/sbin/dnsmasq']] for n in (1,2,1)]
    expected = ['bin/ubusd-rs','events/netifd-rs']
    expected += [x if native_hook else '/lib/netifd/'+x for x in ['dhcp.script','dhcpv6.script']]
    expected += ['bin/udhcpc-rs' if native_client else '/bin/busybox']*(2 if early else 3)
    assert run['hashes'] == [artifacts[x] for x in expected]
    stages = ['first','rebound']+([] if early else ['next'])+['stop']
    sample = run['sample']
    assert list(sample) == stages and all(sample[a][0]<sample[b][0] for a,b in zip(stages, stages[1:]))
    assert 0 < sample['first'][0] < 15 and 85 < sample['rebound'][0] < 115
    assert sample['stop'][0] <= elapsed(run) <= 201
    assert run['residual'] == [0]*4
    assert sample['first'][1:] == [1,0,1,0,0,0]
    assert sample['rebound'][1:] == [1,1,1,0,0,0]
    assert run['resolved']['first'] == [1] and run['resolved']['rebound'] == [2]
    if not early:
        assert 55 <= sample['next'][0] - sample['rebound'][0] < 68
        assert sample['next'][1:] == [1+first,1+second,1,0,0,0]
        assert run['resolved']['next'] == [dst]
    assert sample['stop'][1:5] == sample[stages[-2]][1:5]
    assert sample['stop'][5:] == [first,second]
    if not pilot:
        if probe:
            assert run['callbacks'] == [4,0]
        else:
            # Earlier strace -f output can split execve calls across rows.
            assert 0 < run['callbacks'][0] <= (4 if early else 5) and run['callbacks'][1] == 0
        assert run['link']['first'] == [0,2,0,2]
        assert run['link']['rebound'] == [2,3,0,3]
        sent = 0 if early else 1
        for name in ('next','stop'):
            assert run['link'][name] == [2+sent*first,3,sent*second,3]
            sent += 1
    both = len(run['active'].get('before', [])) == 2
    if early and (old or both):
        assert run['active'] == {'before': [1, 1], 'after': [first, second]}
    elif early:
        assert run['active'] == {'before':[1],'after':[first]}
    if old:
        assert run['probe'] == [second, 1+first, 1, 2+second, 0, first, second, first, 1]
    if tag.endswith('-pool'):
        assert run['probe'] == [first, 1, 1+second, 1, 1+first, first, second, 1] + ([second] if both else [])
    print(tag, 'destination', dst, 'ACK/Discover/Release A,B', sample['stop'][1:], 'leases', run['active'])


def verify_selector(run, artifacts):
    side = run['side'][0]
    active = run['side'].endswith('-active')
    assert 0 < elapsed(run) <= 81
    hook = '' if side == 'E' else '/lib/netifd/'
    daemon = '/sbin/netifd' if side == 'S' else 'events/netifd-rs'
    busy = artifacts['/bin/busybox']
    client = artifacts['bin/udhcpc-rs']
    assert run['hashes'] == [
        artifacts['/usr/sbin/dnsmasq'], artifacts['bin/ubusd-rs'],
        '9517db82e694624559c41f3773f3f18bf5d3cd1b0ffc41bfb514fa2c08d08062',
        '34fe54e96fddddd1f4edc4f5fd41572f3950dbe284ec72d7e5d66c1872db5b3a',
        artifacts[hook+'dhcp.script'], artifacts[hook+'dhcpv6.script'], artifacts[daemon],
        busy, client, busy, client, busy, client, busy, busy, busy]
    assert run['execs'] == [3, 15 if active else 9, 0]
    replacing = run['side'].endswith(('-quick', '-link'))
    if replacing:
        assert run['replaced'] == ['stock', 'selected']
        if run['side'].endswith('-quick'):
            assert 'absent' not in run and run['lifetimes'] == [3, 0, 0]
        else:
            assert run['absent'] == [[s, 0, 0, 0, 0, 1, 'false'] for s in ('stock', 'selected')]
            if 'lifetimes' in run:
                assert run['lifetimes'] == [3, 0, 0]
    steps = []
    refusals = []
    for n, name in enumerate(('stock', 'selected', 'restored')):
        acks = (1 + active)*n + 1
        releases = 0 if replacing else n
        steps.append([name, 'up', acks, releases, 1, 1, 1, 1])
        if active:
            acks += 1
            steps.append([name, 'renewed', acks, n, 1, 1, 1, 1])
            steps.append([name, 'released', acks, n+1, 0, 0, 0, 0])
        refusals.append([len(steps), 'publish' if side == 'E' else 'notify'])
        if not replacing or name == 'restored':
            steps.append([name, 'down', acks, releases + 1, 0, 0, 0, 0])
    assert run['steps'] == steps and run['refusals'] == refusals
    print(run['side'], 'selector', run['execs'], 'refused', len(refusals))


def audit(directory=D, runs=None):
    if not __debug__:
        sys.exit('Enable assertions')
    with (directory/'artifacts.csv').open() as source:
        artifacts = {r['name']: r['sha256'] for r in csv.DictReader(source) if r['source'] != 'wanT'}
    archived = runs is None
    if archived:
        runs = json.loads((directory/'rebind.json').read_text())
    main = ['V'] + [x+s for s in ('', '-stop', '-pool', '-old') for x in 'VHEBV']
    switches = ['V', 'E', 'V', 'S', 'S-active', 'V-active', 'E-active', 'S-active']
    links = [s + '-' + suffix for suffix in ('link', 'quick') for s in 'VESV']
    if archived:
        runs += json.loads((directory/'rebind-link.json').read_text())
    elif runs and runs[0]['side'] == 'V-link':
        main = switches = []
    else:
        links = []
    assert [r['side'] for r in runs] == main + switches + links
    for i, run in enumerate(runs):
        if i < len(main):
            verify(run, artifacts, i == 0)
        else:
            verify_selector(run, artifacts)


if __name__ == '__main__':
    if len(sys.argv) > 1:
        if len(sys.argv) < 4 or sys.argv[1] != '--extract':
            sys.exit('Use --extract NEW_OUTPUT LOG ... or no arguments to replay')
        data = []
        for path in sys.argv[3:]:
            source = Path(path)
            assert source.with_name('exit').read_text().strip() == '0'
            data.extend(extract(source.read_text().splitlines()))
        audit(runs=data)
        with Path(sys.argv[2]).open('x') as out:
            out.write('[\n'+',\n'.join(map(json.dumps, data))+'\n]\n')
    else:
        audit()
