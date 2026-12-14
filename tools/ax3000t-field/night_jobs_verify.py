"""Export synthetic rpcd observations and check Q2/Q3 offline."""
import ast
import csv
import json
import sys
from pathlib import Path

D = Path(__file__).resolve().parents[2]/'docs/reviews/ax3000t-night-20261213'
BASE = 'base delayed seven eight drained recovered'.split()
EXTRA = 'cancel cancel-end reconnect reconnect-end'.split()
PROBES = 'configs rc hosts wifi configs'.split()
DEMO = dict(start=12, stop=20, enabled=False)
PAYLOADS = {'configs': {'configs':['network','rpcd']}, 'reload':None, 'hosts':{}, 'wifi':{}, 'rc':{'demo':DEMO}}


def export(log):
    window = None
    for line in log.read_text().splitlines():
        kind, *args = line.split()
        if kind in ('isolated','clean','cargo'):
            continue
        if kind == 'side':
            if window:
                yield window
            window = dict(side=args[0], stages={})
        elif kind in ('bus','net','rpc','newbus'):
            window[kind], = args
        elif kind == 'stage':
            stage = dict(calls=[])
            window['stages'][args[0]] = stage
        elif kind == 'call':
            key, rc, us, body = args
            assert json.loads(body) == (None if int(rc) else PAYLOADS[key])
            stage['calls'].append([key,int(rc),int(us)])
        elif kind == 'state':
            stage['state'] = list(map(int,args))
        elif kind == 'reply':
            assert ast.literal_eval(' '.join(args[1:])) == {'demo':dict(DEMO, running=True)}
            stage.setdefault('running', []).append(int(args[0]))
        elif kind == 'exit':
            stage.setdefault('exits', []).append(list(map(int,args)))
        elif kind == 'done':
            window['completed'] = [args.count('worker'),args.count('delayed')]
        else:
            raise ValueError(kind)
    if window:
        yield window


def verify(window, extra, partial=False, completed=True):
    stages = window['stages']
    m = window['side']=='M'
    expected = BASE + (EXTRA if extra else [])
    assert list(stages) == (expected[:-1] if partial else expected)
    with (D/'artifacts.csv').open() as f:
        hashes = {r['name']:r['sha256'] for r in csv.DictReader(f)}
    assert window['bus']==hashes['/sbin/ubusd'] and window['net']==hashes['/sbin/netifd']
    assert window['rpc']==hashes['bin/rpcd-rs' if m else '/sbin/rpcd']
    if extra:
        assert window['newbus']==window['bus']
    for label, stage in stages.items():
        calls = stage['calls']
        n = {'delayed':8, 'eight':1, 'recovered':1}.get(label,0)
        assert [k for k,_,_ in calls]==['reload']*n+PROBES
        for key,rc,us in calls:
            full = label in ('eight','cancel','reconnect') and key!='configs'
            assert us>0 and rc==(247 if m and full else 0)
        fd,threads,children,workers,delayed = stage['state']
        assert workers == {'seven':7,'eight':8,'cancel':8,'reconnect':8}.get(label,0)
        assert delayed == {'delayed':8,'seven':8,'eight':8,'drained':8 if m else 9}.get(label,0)
        if workers==delayed==0:
            assert [fd,threads,children]==[7,1,0]
        if label in ('cancel','reconnect'):
            assert stage['exits']==[[249 if label=='cancel' else 246,0]]*8
    assert stages['drained']['running']==[0]*8
    if completed:
        assert window['completed']==[24 if extra else 8,9 if m else 10]


def main():
    if not __debug__:
        sys.exit('Enable assertions')
    if len(sys.argv)>1:
        for window in export(Path(sys.argv[1])):
            print(json.dumps(window,separators=(',',':')))
        return
    for n in (3,4,5,6):
        rows = [json.loads(line) for line in (D/f'jobs0{n}.jsonl').read_text().splitlines()]
        assert ''.join(r['side'] for r in rows) == ('V' if n==4 else 'VVVMMV')
        for i, row in enumerate(rows):
            if n==4:
                assert row['stages'].pop('cancel')=={'calls':[]}
            verify(row, n>=5, n==5 and i==5, not (n==4 or (n==5 and i==5)))
        if n in (3,6):
            for side in ('V','M'):
                calls = [c for w in rows if w['side']==side for s in w['stages'].values() for c in s['calls']]
                configs = [us for k,_,us in calls if k=='configs']
                print(n,side,'calls',len(calls),'denials',sum(rc!=0 for _,rc,_ in calls),
                      'configs',len(configs),'max us',max(configs))
    print('Q2/Q3 OK')


if __name__ == '__main__':
    main()
