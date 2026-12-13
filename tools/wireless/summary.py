#!/usr/bin/env python3
"""Read only raw wireless trials; reject incomplete or misordered experiments."""
import csv
from pathlib import Path
from statistics import median, mean
import sys


def rows(root, file):
    with (root/file).open() as stream:
        return list(csv.DictReader(stream))


def measurements(data, metric, series, batch):
    samples = [float(row[metric]) for row in data]
    if any(v < 0 for v in samples):
        raise ValueError(f"{metric}: negative sample")
    zeros = samples.count(0.0)
    if zeros:
        print(f"  {data[0]['case']} {metric}: {zeros} zero-valued samples retained")
    if len(samples) != series*4*batch:
        raise ValueError(f"{metric}: wrong trial count: {len(samples)}")
    if "".join(r["arm"] for r in data) != ("A"*batch + "B"*(2*batch) + "A"*batch)*series:
        raise ValueError("not consecutive ABBA")
    result = []
    for arm in "AB":
        values = [value for row, value in zip(data, samples) if row["arm"] == arm]
        means = [mean(values[i:i+batch]) for i in range(0, len(values), batch)]
        if any(value == 0 for value in means):
            raise ValueError(f"{metric}: zero batch mean; unresolved")
        result.append((median(means), median(abs(a/b-1) for a, b in zip(means[::2], means[1::2]))))
    return result


def compare(root, file, cases, batch, handler):
    print(file)
    raw = rows(root, file)
    count = 8 if handler else 4
    if {r["case"] for r in raw} != set(cases):
        raise ValueError("wrong cases")
    for case in cases:
        data = [r for r in raw if r["case"] == case]
        group = "group" if handler else "pair"
        per = 4*batch if handler else 2
        if not all(int(r[group]) == i//per for i, r in enumerate(data)):
            raise ValueError("wrong group")
        (a, x), (b, y) = measurements(data, "cpu_us" if handler else "cpu_ns", count, batch)
        reduction = 1 - b/a
        gate = max(.10, 3*x, 3*y)
        verdict = "above" if abs(reduction) > gate else "unresolved"
        print(f"  {case:12s} CPU {a:.2f} -> {b:.2f}; reduction {reduction:.1%}; "
              f"noise {x:.1%}/{y:.1%}; gate {gate:.1%} ({verdict})")
        if not handler:
            for field in ("sha256", "bytes", "iterations"):
                if len({r[field] for r in data}) != 1:
                    raise ValueError("changed witness or sample size")
        metrics = ("wall_us", "hwm_KiB", "rss_KiB", "pss_KiB") if handler else (
            "wall_ns", "allocs", "reallocs", "requested_B")
        values = []
        for field in metrics:
            medians = (median(float(r[field]) for r in data if r["arm"] == arm) for arm in "AB")
            values.append(f"{field} {'/'.join(f'{v:.2f}' for v in medians)}")
        print("    "+", ".join(values))


if __name__ == "__main__":
    path = Path(sys.argv[1])
    for file in ("dynamic-prototype.csv", "projection.csv"):
        if file == "projection.csv" or (path/file).exists():
            compare(path, file, ["floor", "single", "dense"], 1, False)
    batches = [("handler.csv", 1)]
    for name in ("handler-replication.csv", "handler-corrected.csv", "handler-he.csv"):
        if (path/name).exists():
            batches.append((name, 8))
    if len(batches) < 2:
        raise ValueError("missing batch-of-eight trial")
    for file, batch in batches:
        compare(path, file, ["floor", "base", "multi", "ap-sta", "transition", "unchanged"], batch, True)
    effects = rows(path, "effects.csv")
    passed = [r for r in effects if r["verdict"] == "match"]
    rejected = {r["case"] for r in effects if r["verdict"] == "closed"}
    if len(passed) != 124 or len(effects) != 128 or len({r["case"] for r in effects}) != len(effects) or (
            rejected != {"adhoc-secured", "mesh-secured", "sta-compat", "sta-mixed-eap"}):
        raise ValueError("unexpected configuration acceptance")
    print("Mocked cohort, excluding deliberate departures:",
          {k: sum(int(r[k]) for r in passed) for k in list(effects[0])[2:]})
    if (path/"trace.csv").exists():
        trace = rows(path, "trace.csv")
        hit = sum(int(r["trace_entries"]) > 0 for r in trace)
        print(f"{hit}/{len(trace)} named upstream entries with at least one observation")
    if (path/"sizes.csv").exists():
        sizes = rows(path, "sizes.csv")
        if [r["version"] for r in sizes] != ["base", "plain", "native", "recovery-control"]:
            raise ValueError("incomplete size comparison")
        for r in sizes:
            print(r["version"], "delta vs baseline (B)",
                  {f:int(r[f])-int(sizes[0][f]) for f in ("elf_B","rootfs_B")})
