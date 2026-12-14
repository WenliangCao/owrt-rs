"""Export only aggregate counters from paired gate and capture outputs."""
import csv
import json
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from analyze import memory, snapshot


def export(private, directory):
    ref = (private / 'gateOK/out').read_text().splitlines()[:3]
    data = []
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / 'sample'
        for i, folder in enumerate(sorted(private.glob('mem[0-9][0-9]'))):
            text = (folder/'out').read_text().splitlines()
            if folder.name != f'mem{i:02}' or text[:3] != ref or 'healthy' not in text:
                raise ValueError('gate or sequence mismatch')
            end = text.index('healthy')
            path.write_text('\n'.join(text[end+1:])+'\n')
            stats, tasks = snapshot(path)
            flows = next(line for line in text if line.startswith('flows '))
            buddy = next(line for line in text if line.startswith('Node '))
            row = dict(run=folder.name, utc=(folder/'journal').read_text().split()[1],
                       uptime_s=float(stats['begin']), capture_s=float(stats['end']-stats['begin']),
                       flows=int(flows.split()[1]), hw=int(flows.split()[2]),
                       buddy_orders=' '.join(str(int(v)) for v in buddy.split()[4:]))
            for key in ('MemAvailable', 'Cached', 'Slab', 'SUnreclaim', 'Shmem', 'KernelStack',
                        'PageTables', 'VmallocUsed', 'temp_mC', 'wan_rx_dropped', 'eth0_rx_dropped'):
                row[key] = stats[key]
            data.append((row, memory(tasks)))
    with (directory/'series.csv').open('w') as out:
        writer = csv.DictWriter(out, fieldnames=list(data[0][0]), lineterminator='\n')
        writer.writeheader()
        writer.writerows(row for row, _ in data)
    (directory/'anon.json').write_text(json.dumps(dict((r['run'], m) for r,m in data), indent=2)+'\n')


if __name__ == '__main__':
    export(Path(sys.argv[1]), Path(sys.argv[2]))
