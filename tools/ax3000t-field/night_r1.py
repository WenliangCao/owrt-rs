"""Extract and audit isolated LuCI getFeatures samples."""
import hashlib
import json
import re
import sys
from pathlib import Path

D = Path(__file__).resolve().parents[2] / 'docs/reviews/ax3000t-night-20261213/r1'
ORDER = 'OOHBRDNSVONNOVNNV'


def extract(p):
    paths = [(p/'r1/full'/f'{i}{v}', v) for i, v in enumerate(ORDER, 1)]
    for f in sorted(p.glob('r1*/test'), key=lambda f: f.stat().st_mtime):
        paths.append((f, (f.parent/'test.cmd').read_text().split()[-1]))
    for f, v in paths:
        text = f.read_text()
        assert 'isolated\n' in text
        samples = []
        answers = set()
        for line in text.splitlines():
            if line.startswith('reply '):
                _, t, body = line.split(' ', 2)
                a = json.loads(body)
                assert a['id'] == 7 and a['jsonrpc'] == '2.0' and a['result'][0] == 0
                assert len(a['result'][1]) == 24
                answers.add(hashlib.sha256(json.dumps(a, sort_keys=True).encode()).hexdigest())
                samples.append(int(t))
            elif line == 'cancel':
                samples.append(None)
        answer, = answers
        board = f.name == 'test'
        yield dict(name=f.parent.name if board else f.name, v=v,
                   result=answer, us=samples, raw=hashlib.sha256(f.read_bytes()).hexdigest(),
                   exe=re.findall(r'(?m)^([a-f0-9]{64})  /proc/', text),
                   ticks=[list(map(int, x)) for x in re.findall(r'ticks (\d+) (\d+)', text)],
                   anon=list(map(int, re.findall(r'RssAnon: (\d+)', text))),
                   gate=(f.parent/'post').read_text().endswith('healthy\n') if board else None)


if __name__ == '__main__':
    if len(sys.argv) == 3 and sys.argv[1] == '--extract':
        (D/'windows.json').write_text(json.dumps(list(extract(Path(sys.argv[2]))), indent=1)+'\n')
    rows = json.loads((D/'windows.json').read_text())
    for x in rows:
        print(x['name'], x['v'], x['result'][:8], len(x['us']), x['gate'], sum(x['anon'][3:]))


def audit():
    import csv
    from collections import Counter
    rows = json.loads((D/'windows.json').read_text())
    assert ''.join(x['v'] for x in rows) == ORDER+'OOON'
    assert [x['gate'] for x in rows] == [None]*17+[False, False, True, True]
    assert len({x['result'] for x in rows}) == 1
    o, n, v = (rows[i]['exe'] for i in (0, 6, 8))
    assert len(set(o+n+v)) == 9
    for i, x in enumerate(rows):
        half = 8 if i < 19 else 1
        assert len(x['us']) == 2*half+1 and x['us'][half] is None
        assert all(0 < t < 3000000 for t in x['us'][:half]+x['us'][half+1:])
        assert len(x['ticks']) == len(x['anon']) == 6
        for a, b in zip(x['ticks'], x['ticks'][3:]):
            assert a[1] == b[1] and a[0] <= b[0]
        variant = x['v']
        expected = [n[j] if variant in codes else o[j] for j, codes in enumerate(('HDN','BDNS','RNS'))]
        if variant == 'S':
            expected[0] = rows[7]['exe'][0]
        assert x['exe'] == (v if variant == 'V' else expected)
    with (D/'health.csv').open() as f:
        health = list(csv.DictReader(f))
    assert Counter(x['kind'] for x in health) == dict(lan=203, dns=34, luci=34, v4=34, v6=34)
    assert all(x['ok'] == '1' for x in health)
    assert [int(x['slot']) for x in health if x['kind']=='lan'] == list(range(203))
    d = D.parent/'r2'
    ids = {name: digest for digest, name in (s.split() for s in (d/'identity').read_text().splitlines())}
    head, *blocks = (d/'steps.txt').read_text().split('STEP ')
    assert [s.split()[0] for s in head.splitlines()] == [ids[k] for k in ('sbin/procd','sbin/ubusd','sbin/rpcd','usr/sbin/uhttpd','sbin/uci')]
    assert rows[7]['exe'][0] == ids['usr/sbin/uhttpd']
    old = [ids['usr/libexec/owrt-'+k] for k in ('stock/sbin/validate_data','stock/sbin/kmodloader','cgi-io/stock','uclient/stock','ujail/stock','fwtool/stock')]
    new = [ids['sbin/uci']]*2 + [ids['usr/sbin/uhttpd']]*2 + [ids['usr/libexec/owrt-'+k+'/native'] for k in ('ujail','fwtool')]
    names = 'validation kmodloader cgi-io uclient ujail fwtool'.split()
    active = old.copy()
    assert len(blocks) == 13
    for i, block in enumerate(blocks):
        lines = block.splitlines()
        if i:
            j = i-1 if i<=6 else [0,2,4,1,3,5][i-7]
            assert lines[0] == names[j]+('-on' if i<=6 else '-off')
            active[j] = (new if i<=6 else old)[j]
        assert [s.split()[0] for s in lines[1:7]] == active
        assert lines[7:12] == blocks[0].splitlines()[7:12] and lines.count('OK') == 1
        assert ('SUPERVISED' in lines) == ('RESUME 0 1048576' in lines) == (i in (0,6,9,12))
    assert active == old and blocks[-1].endswith('RESTORED\n')
    for name, count, ignored in [('tests',241,1),('entropy',20,0),('wifi',1,0)]:
        data = (d/(name+'.txt')).read_text()
        totals = re.findall(r'test result: ok. (\d+) passed; 0 failed; (\d+) ignored;', data)
        assert [sum(map(int, group)) for group in zip(*totals)] == [count, ignored]
    print('R1–4 OK')


if __name__ == '__main__':
    audit()
