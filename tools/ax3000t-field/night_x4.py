"""Recompute X4 diagnostics from de-identified observations only."""
import csv
import json
from pathlib import Path


def audit(directory):
    with (directory/'series.csv').open() as f:
        rows = list(csv.DictReader(f))
    anon = json.loads((directory/'anon.json').read_text())
    assert [r['run'] for r in rows] == list(anon) == [f'mem{i if i < 25 else i + 5:02}' for i in range(len(rows))]
    for r in rows:
        r['log'] = anon[r['run']]['logd']['anon_kib']
        r['free'] = 4*sum(int(v) << i for i,v in enumerate(r['buddy_orders'].split()))
        assert int(r['log_gen']) == 0 and float(r['capture_s']) > 0
        assert int(r['gate_available']) >= 71680
    pairs = list(zip(rows, rows[1:]))
    gaps = [(a,b) for a,b in pairs if b["run"] == "mem30"]
    for a,b in gaps:
        assert 10795 < float(b["uptime_s"])-float(a["uptime_s"]) < 10805
    pairs = [pair for pair in pairs if pair not in gaps]
    assert all(1795 < float(b['uptime_s'])-float(a['uptime_s']) < 1805 for a,b in pairs)
    for n in sorted({17, len(rows)-1}):
        delta = {k:int(rows[n][k])-int(rows[0][k]) for k in (
            'MemAvailable','free','Cached','Shmem','Slab','SUnreclaim','KernelStack',
            'PageTables','VmallocUsed','reported_anon','log','log_ticks','log_minflt',
            'wan_rx_dropped','eth0_rx_dropped','wan_tx_dropped','eth0_tx_dropped')}
        print('X4 through', rows[n]['run'], delta, 'log increases', sum(b['log']>a['log'] for a,b in pairs[:n]))
    for n,expected in [(29,1216),(41,1428)]:
        match = [r for r in rows if r['run']==f'mem{n:02}']
        if match:
            print('holdout',n,match[0]['log'], 'error KiB',match[0]['log']-expected)
    for key in ('MemAvailable','free','flows','anon_reporters','temp_mC'):
        values = [int(r[key]) for r in rows]
        print(key,min(values),max(values))
    for rising in (True,False):
        print('available rise' if rising else 'available fall',max(
            ((int(b['MemAvailable'])-int(a['MemAvailable']))*(1 if rising else -1),
             a['run'],b['run'],b['log']-a['log']) for i,a in enumerate(rows) for b in rows[i+1:]))
    for low in (False,True):
        group = []
        for a,b in pairs:
            dt = float(b['uptime_s'])-float(a['uptime_s'])
            rates = [(int(b[k])-int(a[k]))/dt for k in ('wan_rx_dropped','wan_rx_packets','eth0_rx_packets')]
            assert min(rates)>=0
            if (rates[0]<5.3) == low:
                group.append(rates)
        print('wan low',low,len(group),'ranges/s',[(round(min(x),3),round(max(x),3)) for x in zip(*group)])


if __name__ == '__main__':
    audit(Path(__file__).resolve().parents[2]/'docs/reviews/ax3000t-night-20261213')
