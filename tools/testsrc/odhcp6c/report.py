#!/usr/bin/env python3
"""Check campaign balance and reproduce the cross-run timing table.
Positive percentages mean lower host process CPU, not on-device speedups.
"""
import argparse
import csv
from pathlib import Path
from statistics import median

from verify import N, SCENARIOS, TRIALS, check

BUILDS = ['Os', 'O3', 'Rust']
EXPECTED = [0, N, 129 * N, N // 6, N, N // 6]


def sample(path):
    with path.open(newline='') as stream:
        lines = list(csv.reader(stream))
    check(lines[0] == 'scenario block position build iterations checksum cpu_ns'.split(),
          f'{path}: wrong header')
    cursor = iter(lines[1:])
    samples = {}
    for scenario, checksum in zip(SCENARIOS, EXPECTED, strict=True):
        times = {key: [] for key in BUILDS}
        for block in range(TRIALS):
            i = block % len(BUILDS)
            forward = BUILDS[i:] + BUILDS[:i]
            for pos, build in enumerate(forward + forward[::-1]):
                row = next(cursor, [])
                expected = list(map(str, (scenario, block, pos, build, N, checksum)))
                check(row[:-1] == expected and row[-1].isdigit() and int(row[-1]) > 0,
                      f'{path}: incomplete or unexpected row at {scenario} {block}/{pos}')
                times[build].append(int(row[-1]) / N)
        pairs = (median(abs(a / b - 1) for a, b in zip(t[::2], t[1::2], strict=True))
                 for t in times.values())
        samples[scenario] = [median(t) for t in times.values()], max(pairs)
    check(next(cursor, None) is None, f'{path}: extra results')
    return samples


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('csv', nargs='+', type=Path)
    runs = [sample(p) for p in parser.parse_args().csv]
    for name in SCENARIOS:
        medians, noise = zip(*(r[name] for r in runs), strict=True)
        floor = max(0.05, *noise)
        columns = [' / '.join(f'{v:.2f}' for v in column)
                   for column in zip(*medians, strict=True)]
        clears = [label for j, label in enumerate(BUILDS[:2])
                  if all(1 - row[2] / row[j] > floor for row in medians)]
        print(' | '.join([name, *columns, f'A/A {max(noise):.1%}',
                          'clears: ' + (', '.join(clears) or 'neither')]))


if __name__ == '__main__':
    main()
