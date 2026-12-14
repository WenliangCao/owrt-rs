#!/usr/bin/env python3
"""Check the frozen warm/calibration/ABBA record. Never infer device speed."""
import argparse
import json
from pathlib import Path
from statistics import median


CASES = ("caps", "mount", "aliases")
ORDER = "CRCC" + "CRRC" * 5


def schedule(lines):
    observed = [row.split()[1] for row in lines if row.startswith("BENCH ")]
    if observed == [case for case in CASES for _ in ORDER]:
        return "contiguous"
    if observed == [CASES[(i + j) % 3] for j in range(len(ORDER)) for i in range(3)]:
        return "rotated"
    raise ValueError("unexpected cross-case schedule")


def score(lines):
    schedule(lines)
    order = ORDER
    records = {case: [] for case in CASES}
    for row in lines:
        if not row.startswith("BENCH "):
            continue
        _, name, number, tag, count, wall, cpu, peak = row.split()
        batches = records[name]
        i = len(batches)
        if int(number) != i or i >= len(order) or order[i] != tag or int(count) != (1 if i < 2 else 8):
            raise ValueError(f"{name}: wrong batch, order or sample count: {row}")
        metrics = tuple(map(int, (wall, cpu, peak)))
        if min(metrics) <= 0:
            raise ValueError("invalid observation")
        batches.append(metrics)
    result = {}
    for case, batches in records.items():
        if len(batches) != len(order):
            raise ValueError(f"{case}: incomplete benchmark")
        result[case] = {}
        for column, key in enumerate(("wall_us", "cpu_us", "maxrss_kib")):
            values = [row[column] for row in batches]
            pairs = [(2, 3)] + [(i, i + 3) for i in range(4, len(batches), 4)]
            noise = median(abs(values[a] - values[b]) for a, b in pairs)
            c, rust = [median(v for v, tag in zip(values[4:], order[4:]) if tag == variant)
                       for variant in "CR"]
            threshold = max(c * 0.15, 3 * noise)
            result[case][key] = {
                "baseline": c, "native": rust, "median_abs_C_repeat": noise,
                "delta_pct": round(100 * (rust - c) / c, 2),
                "threshold_pct": round(100 * threshold / c, 2),
                "clears_floor": abs(rust - c) > threshold,
            }
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    print(json.dumps(score(parser.parse_args().log.read_text().splitlines()), indent=2))
