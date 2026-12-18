#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
export LC_ALL=C PPE_SCREEN=1
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
"$here/run.sh" "$1" | tee "$work/screen"
python3 - "$work/screen" <<'PY'
from collections import defaultdict
from statistics import median
import sys

groups = defaultdict(list)
for line in open(sys.argv[1]):
    _, marker, data = line.partition("PPE-LAB icount ")
    if not marker:
        continue
    name, runs, trial, *times = data.split()
    runs, trial = int(runs), int(trial)
    aa, bb, first, second, third, fourth = map(int, times)
    rows = groups[name]
    if trial != len(rows) or min(aa, bb, first, second, third, fourth, runs) <= 0:
        raise SystemExit("invalid trial")
    a, b = first + fourth, second + third
    if trial % 2:
        a, b = b, a
    rows.append((a / (2 * runs), b / (2 * runs), b / a, 2 * abs(aa - bb) / (aa + bb)))
if len(groups) != 13 or any(len(rows) != 8 for rows in groups.values()):
    raise SystemExit("incomplete screen")
print("Workload C Rust ratio min max max-AA verdict (TCG virtual ns/op, not A53 cycles)")
for name, rows in groups.items():
    c, r, ratio, noise = zip(*rows)
    verdict = "unresolved"
    if max(noise) <= 1 / 30:
        if max(ratio) < .9:
            verdict = "less-work"
        if min(ratio) > 1.1:
            verdict = "more-work"
    print(f"{name} {median(c):.1f} {median(r):.1f} {median(ratio):.3f} "
          f"{min(ratio):.3f} {max(ratio):.3f} {max(noise):.3f} {verdict}")
PY
