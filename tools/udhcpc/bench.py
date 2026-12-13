"""Host-only, no interface or script execution. A/A controls, ABBA, linked allocation counters."""

import os
from pathlib import Path
import platform
import resource
import statistics
import subprocess as sp

from cases import ACK, BASIC, Case, HEAVY, OFFER, RICH_ACK

HERE = Path(__file__).resolve().parent
LOADS = {"basic": (BASIC, 16000, 9), "wan": (RICH_ACK, 8000, 24), "opaque80": (HEAVY, 2500, 85)}


def flags(out):
    obj = out / "meter.o"
    sp.run(["cc", "-O2", "-fPIC", "-Wall", "-Wextra", "-Werror",
            "-c", HERE / "meter.c", "-o", obj], check=True)
    return f"{obj} -Wl,--wrap=malloc,--wrap=calloc,--wrap=realloc"


def cpu():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def trial(binary, payload, n, keys, instrumented=False):
    case = Case("measure", f"{ACK} B {n} 1", packets=(OFFER, payload))
    trace = case.trace()
    start = cpu()
    proc = sp.run([binary, *case.args], input=trace, capture_output=True,
                  check=True, env={"BENCH": "1"}, timeout=120)
    cost = cpu() - start
    # deconfig: interface only. One bound, then n renewals. Two initial sends.
    expected = f"M {30000*n} {n+2} {n+2} {1+keys*(n+1)}\n".encode()
    if proc.stdout != expected:
        raise ValueError(f"{proc.stdout!r} != {expected!r}")
    if instrumented:
        row = proc.stderr.decode().split()
        if len(row) != 6 or row[0] != "alloc":
            raise ValueError("missing allocation report")
        return list(map(int, row[1:]))
    if proc.stderr:
        raise ValueError(proc.stderr[:100])
    return round(cost * 1_000_000_000 / n, 2)


def percent(x, y):
    return round(100 * (y/x-1), 2)


def timings(c, rust, rounds=7):
    results = {}
    for name, (payload, n, keys) in LOADS.items():
        def once(binary):
            return trial(binary, payload, n, keys)
        once(c)
        once(rust)
        rows = [[once(binary) for binary in (c, rust, rust, c)] for _ in range(rounds)]
        # Use the same-block relative effect, not a ratio of global best runs.
        diffs = [percent(a + d, b + c1) for a, b, c1, d in rows]
        aa_c = [abs(percent(a, d)) for a, _, _, d in rows]
        aa_r = [abs(percent(b, c1)) for _, b, c1, _ in rows]
        noise = max(5, statistics.median(aa_c), statistics.median(aa_r))
        change = statistics.median(diffs)
        results[name] = {
            "renewals_per_run": n,
            "abba_ns": rows,
            "C_median_ns": statistics.median([v for row in rows for v in row[::3]]),
            "Rust_median_ns": statistics.median([v for row in rows for v in row[1:3]]),
            "paired_change_pct": change, "noise_pct": noise,
            "direction": ("unresolved" if abs(change) <= noise else
                          "improvement" if change < 0 else "regression"),
        }
    return results


def costs(c, rust):
    results = {}
    for name, (payload, n, keys) in LOADS.items():
        results[name] = {}
        for tag, binary in (("C", c), ("Rust", rust)):
            # Subtract the same invocation with no renewals, including startup,
            # DISCOVER/REQUEST, deconfig, bound and process exit.
            samples = [trial(binary, payload, k, keys, True) for k in (0, n, 2*n)]
            change = [(samples[1][i]-samples[0][i])/n for i in (0, 1)]
            if change[0] <= 0 or any(samples[2][i]-samples[1][i] != samples[1][i]-samples[0][i]
                                     for i in (0, 1)):
                raise ValueError(f"non-linear or missing linked counts: {samples}")
            results[name][tag] = {
                "direct_allocs_per_renew": change[0], "requested_bytes_per_renew": change[1],
                "rows_at_0_n_2n": samples,
            }
    return results


def run(c, rust, counted_c, counted_rust):
    available = os.sched_getaffinity(0)
    try:
        # Keep the four processes in a block on one logical CPU when permitted.
        os.sched_setaffinity(0, {min(available)})
        pinned = True
    except OSError:
        pinned = False
    try:
        return {"arch": platform.machine(), "pinned": pinned,
                "timings": timings(c, rust), "costs": costs(counted_c, counted_rust)}
    finally:
        if pinned:
            os.sched_setaffinity(0, available)
