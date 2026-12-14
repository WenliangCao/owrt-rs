#!/usr/bin/env python3
"""D7. Check every answer against one complete C run, with timings reported separately."""
from collections import Counter
import csv
import json
import math
from pathlib import Path
import sys

if not __debug__:
    raise RuntimeError('Use standard Python without -O')
ROOT = Path(__file__).resolve().parents[2] / 'docs/reviews/ax3000t-night-20261213'
WINDOWS = {group+v: v for group in ['first','next'] for v in 'TVHM'}
WINDOWS.update({f'case{i}': 'T' for i in range(3, 25)})


def export(folder):
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from night_cycles_export import dns
    for name in WINDOWS:
        rc = int((folder / f'{name}.rc').read_text())
        stages = dns((folder / name).read_text())
        print(json.dumps(dict(run=name, rc=rc, stages=stages), separators=(',', ':')))


def check(row, sha):
    assert row['rc'] == 0
    stage, = row['stages']
    assert stage['mode'] == 'stale' and stage['sha'] == sha and not stage['fifo']
    assert stage['stop'][:2] == ['stale', '0']
    answers = stage['ask']
    assert len(answers) == 60
    hot = {}  # Key by transport which filled the cache, including background refresh.
    sent, seen = [], []
    for i, record in enumerate(answers):
        seq, label, protocol, ms, answer, ttl, us, count = record
        seed = i < 20
        index = i % 4 if seed else (i - 20) // 2 % 4
        second = 0 if seed else 2 + (i-20) // 8
        follow = not seed and i % 2 == 1
        suffix = 'ptr' if index >= 2 else 'a'
        prefix = 'seed' if seed else 'follow' if follow else str(second)
        tcp = (index % 2 == 0) == (seed or follow)
        assert seq == i+1 and label == prefix + '-' + suffix
        assert protocol == ('tcp' if tcp else 'udp')
        assert 0 < us < 1_000_000 and second == ms // 1000 == (ms + math.ceil(us/1000)) // 1000
        assert count == 1 + int(second >= 4)
        cold = seed or (second >= 5 and not follow)
        assert ttl == (3 if cold or (second >= 4 and follow) else max(0, 3-second))
        if suffix == 'a':
            assert answer == ('2' if second >= 5 or (second == 4 and follow) else '1')
        else:
            assert sorted(answer) == list('fst')
            if cold:
                assert answer == 'fst'
            else:
                via_tcp = bool(index % 2) if second >= 4 and follow else index % 2 == 0
                assert answer == hot.setdefault(via_tcp, answer)
        if seed or (second >= 4 and not follow):
            sent.append([seq, protocol, 0, count, 0])
        seen.append([seq,label,protocol,second,answer,ttl,count])
    assert [item[:-1] for item in stage['up']] == sent
    return (hot[False], hot[True]), (seen, sent)


def verify():
    with (ROOT / 'artifacts.csv').open() as source:
        ids = {(r['target'],r['name']):r['sha256'] for r in csv.DictReader(source)}
    dns = {'T':'097a9e21a2ca479cf5add1725e672d48179e7973eea836d030eafbea588cab87',
           'V':ids['A53','/usr/sbin/dnsmasq'], 'H':ids['aarch64-unknown-linux-musl','frozen'],
           'M':ids['aarch64-unknown-linux-musl','bin/dnsmasq-rs']}
    results = {}
    timings = {v: [] for v in 'TVHM'}
    for row in map(json.loads, (ROOT / 'cycles-stale.jsonl').read_text().splitlines()):
        name = row['run']
        variant = WINDOWS[name]
        assert name not in results
        results[name] = check(row, dns[variant])
        timings[variant].extend(q[6] for q in row['stages'][0]['ask'])
    assert results.keys() == WINDOWS.keys()
    for v, values in timings.items():
        runs = [name for name in WINDOWS if WINDOWS[name] == v]
        values.sort()
        print('D7', v, Counter(results[name][0] for name in runs), 'n', len(values),
              'p50/95/99/max us', [values[math.ceil(p*len(values))-1] for p in [.5,.95,.99,1]])
        if v == 'T':
            reference = runs
            assert [r for r in runs if results[r][0][0] != results[r][0][1]] == ['case14']
            assert results['case14'][0] == ('tsf', 'stf')
        else:
            for name in runs:
                matches = [r for r in reference if results[r] == results[name]]
                print(name, 'complete matches', matches)
                assert len(matches) == (8 if v == 'M' else 4)
                assert results[name][0] == (('stf',) * 2 if v == 'M' else ('fts',) * 2)
    print('D7 OK')


if __name__ == '__main__':
    if len(sys.argv) == 3 and sys.argv[1] == '--export':
        export(Path(sys.argv[2]))
    elif len(sys.argv) == 1:
        verify()
    else:
        sys.exit('Usage: night_cycles_stale_verify.py [--export PRIVATE_DIR]')
