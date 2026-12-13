#!/usr/bin/env python3
"""Check archived or newly collected ABBA rows without building any executable."""
import argparse
from fractions import Fraction
import json
from pathlib import Path
from statistics import median


def require(condition, label):
    if not condition:
        raise ValueError(f"inconsistent measurement: {label}")


def check_run(name, data):
    raw = data["raw_cpu_wall_us"]
    require(len(raw) == 7 and all(len(row) == 4 for row in raw), name)
    require(all(len(trial) == 2 and all(type(v) is int and v > 0 for v in trial)
                for row in raw for trial in row), name)
    for i, key in enumerate(("cpu", "wall")):
        aa, bb, paired = [], [], []
        for row in raw:
            a, b, c, d = (trial[i] for trial in row)
            aa.extend((a, d))
            bb.extend((b, c))
            paired.append(Fraction(100 * (b + c - a - d), a + d))
        # Use the exact paired counts, not ratios of column medians.
        delta = median(paired)
        noise = max(Fraction(5), *(median(Fraction(100 * abs(a - b), b)
                                          for a, b in zip(xs[::2], xs[1::2]))
                                   for xs in (aa, bb)))
        direction = "unresolved" if abs(delta) <= noise else "higher" if delta > 0 else "lower"
        saved = data[key]
        require(saved["medians_us"] == [median(aa), median(bb)], f"{name}:{key}:medians")
        require(saved["direction"] == direction, f"{name}:{key}:direction")
        for field, value in (("delta_pct", delta), ("noise_pct", noise)):
            # Collector stores rounded percentages. Inclusive half-cent
            # accommodates either tie direction in its binary floats.
            require(abs(Fraction(str(saved[field])) - value) <= Fraction(1, 200),
                    f"{name}:{key}:{field}")
        print(f"{name:20} {key} {float(delta):+7.2f}%  floor {float(noise):6.2f}%  {direction}")


def audit(results):
    if "benchmark" in results:
        require(results["differential"] == {"upload": 18, "download": 21, "exec": 14, "backup": 8},
                "differential coverage")
        require(results["producer_is_cgi_process"] ==
                {k: {"c": False, "rust": True} for k in ("backup", "exec")}, "process identity")
        runs = dict(results["benchmark"], startup=results["launch_control"])
        expected = {"startup", "backup", "exec"} | {
            f"{k}_{n}" for k in ("upload", "inline", "download") for n in (4096, 4194304)}
    else:
        require(results["requests_per_trial"] == 8, "batch size")
        runs = results["blocks"]
        expected = {"startup", "backup", "exec", "upload", "inline", "download"}
    require(set(runs) == expected, "measurement coverage")
    for name, run in runs.items():
        require(run["pair"] == ["reread" if name.startswith("inline") else "c", "rust"], name)
        check_run(name, run)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", type=Path, nargs="+")
    for filename in parser.parse_args().reports:
        print(filename.name)
        audit(json.loads(filename.read_text()))
