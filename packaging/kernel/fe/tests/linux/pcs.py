# SPDX-License-Identifier: GPL-2.0-only
"""Count dynamic guest instructions in FE symbols, including warmup and direct tests."""
import bisect
from collections import Counter
from pathlib import Path
import sys

symbols = {}
for raw in Path(sys.argv[1]).read_text().splitlines():
    fields = raw.split()
    if len(fields) == 4 and fields[2] in ("T", "t"):
        symbols[int(fields[0], 16)] = (int(fields[1], 16), fields[3])
bases = sorted(symbols)
counts = Counter()
entries = Counter()
for raw in Path(sys.argv[2]).read_text().splitlines():
    pc, n = raw.split()
    pc, n = int(pc, 16), int(n)
    i = bisect.bisect_right(bases, pc)
    if not i:
        continue
    start = bases[i - 1]
    size, name = symbols[start]
    if pc - start >= size or not (name.startswith(("mtk_", "fe_os_")) or "mtk_fe_rs" in name):
        continue
    counts[name] += n
    if pc == start:
        entries[name] += n

if not counts or max(counts.values()) < 100000:
    raise SystemExit("no significant FE instructions: check matched vmlinux and fixed KASLR")
print("guest_instructions symbol_entry_hits symbol")
for name, n in counts.most_common():
    if n >= 5000:
        print(n, entries[name], name)
