"""Export only aggregate counters from paired gate and capture outputs."""
import csv
import hashlib
import json
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from analyze import memory, snapshot


def export(private, directory):
    ref = (private / 'gateOK/out').read_text().splitlines()[:3]
    data = []
    generations = {}
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / 'sample'
        for i, folder in enumerate(sorted(private.glob('mem[0-9][0-9]'))):
            text = (folder/'out').read_text().splitlines()
            if folder.name != f'mem{i if i < 25 else i + 5:02}' or text[:3] != ref or 'healthy' not in text:
                raise ValueError('gate or sequence mismatch')
            journal = (folder/'journal').read_text().splitlines()
            if len(journal) != 2 or ' rc=0 ' not in journal[-1] or journal[-1].split()[-1] != hashlib.sha256((folder/'out').read_bytes()).hexdigest():
                raise ValueError('unfinished or altered sample')
            end = text.index('healthy')
            path.write_text('\n'.join(text[end+1:])+'\n')
            stats, tasks = snapshot(path)
            if stats['boot'] != ref[0] or stats['end'] <= stats['begin']:
                raise ValueError('boot or clock mismatch')
            logs = [(pid,start,v) for pid,(start,name,v) in tasks.items() if name == 'logd']
            (pid,start,v), = logs
            gen = generations.setdefault((pid,start), len(generations))
            flows = next(line for line in text if line.startswith('flows '))
            buddy = next(line for line in text if line.startswith('Node '))
            row = dict(run=folder.name, utc=(folder/'journal').read_text().split()[1],
                       uptime_s=float(stats['begin']), capture_s=float(stats['end']-stats['begin']),
                       flows=int(flows.split()[1]), hw=int(flows.split()[2]),
                       buddy_orders=' '.join(str(int(v)) for v in buddy.split()[4:]))
            for key in ('MemAvailable', 'Cached', 'Slab', 'SUnreclaim', 'Shmem', 'KernelStack',
                        'PageTables', 'VmallocUsed', 'temp_mC', 'wan_rx_dropped', 'eth0_rx_dropped'):
                row[key] = stats[key]
            for dev in ('wan', 'eth0'):
                for key in ('rx_packets', 'tx_packets', 'rx_bytes', 'tx_bytes', 'tx_dropped'):
                    field = f'{dev}_{key}'
                    row[field] = stats[field]
            row.update(log_gen=gen, log_minflt=v[0], log_ticks=v[1]+v[2],
                       reported_anon=sum(t[2][7] or 0 for t in tasks.values()),
                       anon_reporters=sum(t[2][7] is not None for t in tasks.values()),
                       gate_available=int(next(x.split()[1] for x in text if x.startswith('MemAvailable:'))))
            data.append((row, memory(tasks)))
    with (directory/'series.csv').open('w') as out:
        writer = csv.DictWriter(out, fieldnames=list(data[0][0]), lineterminator='\n')
        writer.writeheader()
        writer.writerows(row for row, _ in data)
    (directory/'anon.json').write_text(json.dumps(dict((r['run'], m) for r,m in data), indent=2)+'\n')


if __name__ == '__main__':
    export(Path(sys.argv[1]), Path(sys.argv[2]))
