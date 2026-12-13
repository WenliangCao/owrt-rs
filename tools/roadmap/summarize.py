"""Report all eight balanced blocks. Thresholds use the exact exported decimals."""
import csv
from fractions import Fraction
from pathlib import Path
from statistics import median
import sys


SHAPES = [('source', n) for n in [0, 1, 2, 4, 8, 16, 32, 128, 512]] + [
    (s, 128) for s in ['reverse', 'keep', 'first', 'withdraw', 'sparse', 'drift', 'repeated']
] + [('resolver', n) for n in [0, 1, 2, 8, 32]]
HEADER = ('shape n base_ns candidate_ns median_paired_saving_ns min_saving_ns '
          'max_saving_ns max_abs_aa_ns verdict alloc_ops0 alloc_ops1 bytes0 bytes1').split()


def order(block):
    return 'ABBA' if block % 2 == 0 else 'BAAB'


def verdict(pairs, controls):
    floor = max(map(abs, controls))
    if min(pairs) > floor:
        return 'lower'
    if max(pairs) < -floor:
        return 'higher'
    return 'unresolved'


def load(root):
    values, alloc = {}, {}

    def add(shape, n, block, phase, pos, ns, stats=None):
        key = (shape, n, block, phase, pos)
        if key in values or ns <= 0:
            raise ValueError(f'duplicate or invalid: {key}')
        values[key] = ns
        if stats is not None:
            arm = 'A' if phase == 'AA' else order(block)[pos]
            if min(stats) < 0 or alloc.setdefault((shape, n, arm), stats) != stats:
                raise ValueError(f'allocation count drift: {key}')

    with (root / 'routes.csv').open() as f:
        for r in csv.DictReader(f):
            block = int(r['round'])
            if r['order'] != order(block) or int(r['count']) < 1:
                raise ValueError('bad order/count')
            for pos in range(4):
                ns = Fraction(int(r[f'v{pos+1}']), int(r['count']))
                add(r['shape'], int(r['n']), block, r['phase'], pos, ns)

    with (root / 'resolver.csv').open() as f:
        for r in csv.DictReader(f):
            name, n, block, phase, pos = r['stage'].split('-')
            if name != 'resolver' or int(r['iterations']) != 1000:
                raise ValueError('wrong resolver workload')
            stats = (int(r['allocations']) + int(r['reallocations']), int(r['allocated_bytes']))
            add(name, int(n), int(block), phase, int(pos), Fraction(r['ns_per_op']), stats)
    with (root / 'allocation.csv').open() as f:
        for r in csv.DictReader(f):
            shape, n, arm = r['stage'].split('-')
            key = shape, int(n), arm
            stats = (int(r['allocations']) + int(r['reallocations']), int(r['allocated_bytes']))
            if key in alloc or min(stats) < 0:
                raise ValueError(f'bad allocation sample: {key}')
            alloc[key] = stats
    if alloc.keys() != {(s, n, a) for s, n in SHAPES for a in 'AB'}:
        raise ValueError('incomplete allocation samples')
    expected = {(s, n, b, p, k) for s, n in SHAPES for b in range(8)
                for p in ['AA', 'AB'] for k in range(4)}
    if values.keys() != expected:
        raise ValueError('unexpected or missing samples')
    return values, alloc


def summarize(root):
    values, alloc = load(root)
    for shape, n in SHAPES:
        baseline, candidate, paired, control = [], [], [], []
        for b in range(8):
            for phase in ('AA', 'AB'):
                a, c = (sum(values[shape, n, b, phase, k] for k, x in enumerate(order(b))
                            if x == arm) / 2 for arm in 'AB')
                if phase == 'AA':
                    control.append(a-c)
                else:
                    baseline.append(a)
                    candidate.append(c)
                    paired.append(a-c)
        times = [median(baseline), median(candidate), median(paired),
                 min(paired), max(paired), max(map(abs, control))]
        stats = [alloc[shape, n, arm][i] for i in [0, 1] for arm in 'AB']
        yield [shape, n, *(f'{float(v):.2f}' for v in times), verdict(paired, control), *stats]


if __name__ == '__main__':
    writer = csv.writer(sys.stdout, lineterminator='\n')
    writer.writerow(HEADER)
    writer.writerows(summarize(Path(sys.argv[1])))
