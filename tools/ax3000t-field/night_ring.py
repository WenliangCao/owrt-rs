"""J3. Import numeric results from a private workspace or verify the checked-in set."""
import argparse
import csv
import hashlib
import math
import re
import statistics as stats
import sys
import tempfile
from collections import defaultdict, deque
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import analyze
from night_blocks import schedule

D = Path(__file__).resolve().parents[2] / 'docs/reviews/ax3000t-night-20261213'
HEADERS = {
    'runs': 'run side KiB utc rc bus_sha256 log_sha256 logread_sha256 probe_sha256',
    'mem': 'run mark sent anon_kib rssanon_kib hwm_kib minflt fd',
    'read': 'run sent lines trial got wall_ns daemon_ns client_us verifier_ns',
    'attempt': 'run sent got wait_status fd wall_ns',
    'holding': 'run ready fd wall_ns',
    'bus': 'run sent lines stream got rc fd',
    'jump': 'run previous next',
    'follow': 'run start sent got first last jumps partial exited wait_status',
}


def rows(name):
    with (D / (name+'.csv')).open() as f:
        return list(csv.DictReader(f))


def publish(private):
    data = defaultdict(list)
    for phase in ['pre0', 'pre1', 'pre2', 'm1', 'c1', 'l1', 'p1', 'r1', 'k1']:
        root = private / phase
        if phase != 'pre0':
            for line in (root/'sums').read_text().splitlines():
                digest, path = line.split('  ')
                assert hashlib.sha256((root / path).read_bytes()).hexdigest() == digest
        probe, = [l.split()[0] for l in (root/'identity').read_text().splitlines() if l.endswith('bin/probe')]
        exits = dict(l.split() for l in (root/'exits').read_text().splitlines())
        for line in (root/'runs').read_text().splitlines():
            name, side, size, utc = line.split()
            assert re.fullmatch(r'[A-Za-z0-9]+', name) and side in ['V','M']
            key = phase+'-'+name
            output = (root / (name+'.out')).read_text().splitlines()
            if phase == 'pre0':
                assert not output and exits[name] == '1'
                data['runs'].append([key,side,size,utc,1,'','','',probe])
                continue
            assert exits[name] == '0' and output[-1] == 'stopped'
            hashes = [l.split()[0] for l in output[:3]]
            assert all(re.fullmatch('[0-9a-f]{64}', s) for s in hashes+[probe])
            data['runs'].append([key,side,size,utc,0,*hashes,probe])
            for raw in output[3:-1]:
                kind, *values = raw.split()
                if kind=='mem':
                    assert re.fullmatch(r'[a-z0-9]+', values[0])
                    row = [key, values[0], *map(int,values[1:])]
                else:
                    row = [key,*map(int,values)]
                if kind=='read' and phase=='pre1':
                    row.extend(['',''])
                assert len(row)==len(HEADERS[kind].split())
                data[kind].append(row)
    for kind, header in HEADERS.items():
        with (D/('ring-'+kind+'.csv')).open('w') as f:
            writer = csv.writer(f,lineterminator='\n')
            writer.writerow(header.split())
            writer.writerows(data[kind])


def mixed_counts():
    lengths = [int(r['formatted_length'])-37 for r in rows('lengths') for _ in range(int(r['count']))]
    assert len(lengths)==3023 and math.gcd(2237,len(lengths))==1
    # The unused space at the end becomes unreachable when the next header wraps.
    pos, offsets, counts = 0, deque(), {}
    for i in range(96736):
        size = 32 + (lengths[(i*2237)%len(lengths)] + 4) // 4 * 4
        if pos+size >= 2048*1024:
            offsets = deque(x for x in offsets if x<pos)
            pos = 0
        while offsets and pos <= offsets[0] <= pos+size:
            offsets.popleft()
        offsets.append(pos)
        pos += size
        counts[i+1] = len(offsets)
    return counts


def paired(samples,metric):
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder)/'blocks.csv'
        with path.open('w') as f:
            writer = csv.writer(f)
            writer.writerow('phase block order v1 v2 v3 v4'.split())
            for name,phase,block,order,index,_ in schedule():
                if not index:
                    group = [phase,block,order]
                values = [int(r[metric]) for r in samples[name[1:]]]
                assert len(values)==8
                group.append(stats.mean(values))
                if index==3:
                    writer.writerow(group)
        return analyze.blocks(argparse.Namespace(csv=path,effect=3000000,resolution=1000))


def verify():
    artifacts = {r['name']:r['sha256'] for r in rows('artifacts')}
    runs = {r['run']:r for r in rows('ring-runs')}
    for k,r in runs.items():
        if k=='pre0-pilot16V':
            assert r['rc']=='1'
            continue
        assert r['rc']=='0'
        assert r['bus_sha256']==artifacts['/sbin/ubusd']
        assert r['log_sha256']==artifacts['/sbin/logd' if r['side']=='V' else 'bin/logd-rs']
        assert r['logread_sha256']=='441f60b990c4c8d4f5dca4e9e7cd73bb960b9225d0015b24a16c104569574d45'
    mixed = mixed_counts()
    samples = defaultdict(lambda:defaultdict(list))
    reads = rows('ring-read')
    for r in reads:
        key = r['run']
        n,lines,trial = map(int,[r['sent'],r['lines'],r['trial']])
        lap = (int(runs[key]['KiB'])*1024-1)//108
        retained = mixed[n] if '-mixed' in key else min(lap-(n>lap and n%lap!=0),n)
        assert int(r['got']) == min(lines or retained,retained), r
        if trial:
            assert key.startswith('m1-') and 1<=trial<=8
            samples[n,lines][key[3:]].append(r)
    assert len(reads)==5302
    print('verified',len(reads),'reads',sum(int(r['got']) for r in reads),'records')
    schedule_map = {name[1:]:side for name,_,_,_,_,side in schedule()}
    assert [k[3:] for k in runs if k.startswith('m1-')]==list(schedule_map)
    assert len(samples)==9
    for key,group in sorted(samples.items()):
        for name,side in schedule_map.items():
            assert runs['m1-'+name]['side']==side and runs['m1-'+name]['KiB']=='2048'
            assert [int(r['trial']) for r in group[name]]==list(range(1,9))
        for metric in ('wall_ns','daemon_ns'):
            result = paired(group,metric)
            noise = max(map(abs,result['cost_A_minus_B']['AA']))
            values = [result['median'],*result['interval95'],noise]
            print(key,metric,'V-M us, CI, max |AA|',*[round(float(v)/1000,3) for v in values])
        for side in ('V','M'):
            cohort = [r for k,side0 in schedule_map.items() if k.startswith('AB') and side0==side for r in group[k]]
            wall = sorted(int(r['wall_ns'])/1e6 for r in cohort)
            print(key,side,'wall ms p50/95/99',*[round(wall[math.ceil(q*len(wall))-1],3) for q in (.5,.95,.99)],
                  'mean CPU us D/C/verifier',*[round(stats.mean(int(r[m]) for r in cohort)/scale,2) for m,scale in (
                      ('daemon_ns',1000),('client_us',1),('verifier_ns',1000))])
    memory = rows('ring-mem')
    for mark in ('dry','mixed','blocked'):
        vectors = defaultdict(list)
        for r in memory:
            if r['mark']==mark:
                vectors[int(r['sent'])].append(int(r['anon_kib']))
        print(mark,'anon KiB by input',{n:(min(v),max(v)) for n,v in vectors.items()})
    assert len(runs)==99 and len(rows('ring-follow'))==8
    jumps = {r['run']:r for r in rows('ring-jump')}
    assert len(jumps)==4
    for run in runs:
        checkpoints = [r for r in memory if r['run']==run]
        if run.startswith('pre0-'):
            continue
        assert checkpoints[0]['mark']=='base' and checkpoints[-1]['mark']==('read' if '-mixed' in run else 'end'), run
        assert checkpoints[0]['fd']==checkpoints[-1]['fd']=='7'
        if run.startswith('m1-'):
            anon = {r['mark']:int(r['anon_kib']) for r in checkpoints}
            assert anon['full2']-anon['full']==48
            assert anon['full2']==anon['wrap2']==anon['wrap4']==anon['end']
        if '-dry' in run:
            plateau = [r for r in checkpoints if r['mark']=='dry' and int(r['sent'])>=32768]
            assert len(plateau)==7 and len({(r['anon_kib'],r['minflt']) for r in plateau})==1
        if '-slow' in run:
            short,long = [r for r in rows('ring-follow') if r['run']==run]
            assert list(map(int,list(short.values())[1:]))==[1,2049,2049,1,2049,0,0,0,0]
            assert long['first']=='2049' and long['last']==long['sent']=='43009'
            assert long['jumps']=='1' and long['partial']=='0'
            omitted = int(jumps[run]['next'])-int(jumps[run]['previous'])-1
            assert int(long['got'])+omitted==40961 and jumps[run]['next']==long['sent']
            assert [r['fd'] for r in checkpoints if r['mark']=='blocked']==list('8888877')
            print(run,'missing',omitted)
        if run.startswith('l1-'):
            bus = [list(map(int,list(r.values())[1:])) for r in rows('ring-bus') if r['run']==run]
            if '-boundary' in run:
                assert bus==[[19418,0,0,0,254,7],[19418,1,0,1,0,7],[19418,6096,0,6096,0,7],
                            [19418,6097,0,0,254,7],[19419,100,0,100,0,7]]
                _,before,after,_ = checkpoints
                assert after['mark']=='refused' and after['anon_kib']==before['anon_kib']
                print(run,'HWM KiB / minflt change',*[int(after[c])-int(before[c]) for c in ('hwm_kib','minflt')])
            else:
                assert bus==[[1,1,1,0,0,7],[1,1,1,0,248,71],[2,1,0,1,0,71],[2,1,1,0,0,70]]
        if run.startswith(('p1-','r1-')):
            bus = [list(map(int,list(r.values())[1:])) for r in rows('ring-bus') if r['run']==run]
            attempts = [list(map(int,list(r.values())[1:])) for r in rows('ring-attempt') if r['run']==run]
            expected = [[18000,18000,0,8],[19418,19418,0,8],[20000,0,14,8],[24000,0,14,8],[24000,19417,0,7]]
            status = [[18000,0,1,0,0,8],[19418,0,1,0,0,8],[20000,0,1,0,248,8],[24000,0,1,0,248,8],[24000,0,1,0,0,7]]
            deadline = 4
            if run.startswith('r1-'):
                hold, = [r for r in rows('ring-holding') if r['run']==run]
                assert (hold['ready'],hold['fd'])==('0','8') and int(hold['wall_ns'])>=2000000000
                expected,status = expected[-2:],status[-2:]
                expected[0][-1] = 7
                deadline = 9
            # The ubus CLI discards the passed FD. Reactor cleanup is asynchronous.
            assert bus[-1][-1] in (7,8)
            assert bus[:-1]==status[:-1] and bus[-1][:-1]==status[-1][:-1]
            assert [v[:4] for v in attempts]==expected
            assert all(t>=deadline*10**9 for _,_,rc,_,t in attempts if rc==14)
        if run.startswith('k1-'):
            observed = [(int(r['sent']),int(r['lines'])) for r in reads if r['run']==run]
            assert observed==[(n,1) for i in range(1,80) for n in (i,i+1)]+[(80,0),(336,0)]
    print('J3/J4/J5/J6 OK')


if __name__=='__main__':
    if not __debug__:
        sys.exit('Enable assertions')
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--export',type=Path)
    args = p.parse_args()
    if args.export:
        publish(args.export)
    verify()
