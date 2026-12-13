"""Offline summaries. No network, no device discovery, no automatic approval."""
import argparse
import collections
import csv
import json
import math
import random
import re
import statistics
from fractions import Fraction
from pathlib import Path


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def number(value):
    # Resolve thresholds, clock differences and areas exactly. Do not silently
    # round sub-nanosecond inputs or accept unbounded exponents in lab files.
    require(re.fullmatch(r"[0-9]{1,15}(?:[.][0-9]{1,9})?", value),
            "expected nonnegative decimal, up to 15 integer and 9 fractional digits")
    return Fraction(value)


CLASSES = set("""
hostapd wpa_supplicant netifd dnsmasq odhcpd odhcp6c udhcpc pppd ubusd logd
procd rpcd uhttpd ujail ubus uci nft fw4 ucode jshn napi-wifi napi-eth mt76-tx
ksoftirqd kworker crond netmon other
""".split())
COUNTERS = {"ctxt", "processes", "intr", "softirq"} | {
    f"{dev}_{direction}_{metric}" for dev in ("eth0", "wan")
    for direction in ("rx", "tx") for metric in ("bytes", "packets", "dropped")
}
GAUGES = set("""
MemTotal MemAvailable Slab SUnreclaim KernelStack PageTables Cached Shmem
Dirty Writeback VmallocUsed ct_count ct_max temp_mC
""".split())


def snapshot(path):
    stats, tasks = {}, {}
    lines = Path(path).read_text().splitlines()
    require(lines and lines[0].startswith("begin ") and lines[-1].startswith("end "),
            "incomplete endpoint")
    for line in lines:
        key, *args = line.split()
        if key == "p":
            require(len(args) == 12 and args[2] in CLASSES, "unexpected task")
            pid, start = map(int, args[:2])
            require(pid > 0 and start >= 0 and pid not in tasks, "duplicate or invalid pid")
            values = [None if i >= 6 and v == "-" else int(v)
                      for i, v in enumerate(args[3:])]
            require(all(x is None or x >= 0 for x in values), "negative counter")
            tasks[pid] = (start, args[2], values)
            continue
        require(key not in stats, "duplicate field")
        if key in {"cpu", "cpu0", "cpu1"}:
            values = list(map(int, args))
            require(len(values) >= 8 and min(values) >= 0, "invalid CPU counter")
            stats[key] = values
        else:
            require(len(args) == 1, "bad scalar")
            if key == "boot":
                stats[key] = args[0]
            elif key in {"begin", "end"}:
                stats[key] = number(args[0])
            else:
                require(key in GAUGES | COUNTERS, "unexpected scalar")
                stats[key] = int(args[0])
                require(stats[key] >= 0 or key == "temp_mC", "negative counter")
    require(stats["end"] >= stats["begin"] and "cpu" in stats and "boot" in stats,
            "incomplete or reversed endpoint")
    return stats, tasks


def memory(tasks):
    # No sum of process high-water marks or shared RSS.
    result = {}
    for group in sorted({p[1] for p in tasks.values()}):
        samples = [v for _, name, v in tasks.values() if name == group]
        row = {"count": len(samples)}
        for i, key, op in [(6, "max_hwm_kib", max), (7, "anon_kib", sum), (8, "pss_kib", sum)]:
            values = [v[i] for v in samples]
            row[key] = None if None in values else op(values)
        result[group] = row
    return result


def window(args):
    a, x = snapshot(args.before)
    b, y = snapshot(args.after)
    require(a["boot"] == b["boot"] and a["end"] < b["begin"] and args.hz > 0,
            "cross-boot, overlap, clock reversal or invalid USER_HZ")
    seconds = b["begin"] - a["begin"]
    rate = 1000 / (args.hz * seconds)
    common = [pid for pid in x.keys() & y.keys() if x[pid][:2] == y[pid][:2]]
    require(1 in common, "no stable init")
    counters = {k: b[k] - a[k] for k in COUNTERS & a.keys() & b.keys()}
    require(all(v >= 0 for v in counters.values()), "counter reset")
    cpu = {}
    for key in {"cpu", "cpu0", "cpu1"} & a.keys() & b.keys():
        # Guest time is already part of user/nice. iowait can decrease.
        delta = [b[key][i] - a[key][i] for i in (0, 1, 2, 5, 6, 7)]
        require(min(delta) >= 0, "CPU counter reset")
        cpu[key] = dict(zip(("user", "nice", "system", "irq", "softirq", "steal"), delta))
    lanes = collections.defaultdict(collections.Counter)
    for pid in common:
        delta = [y[pid][2][i] - x[pid][2][i] for i in range(5)]
        require(min(delta) >= 0, "task counter reset")
        lanes[x[pid][1]].update(cpu_ticks=delta[1]+delta[2],
                                waited_ticks_not_added=delta[3]+delta[4], minflt=delta[0])
    busy = sum(cpu["cpu"].values())
    residual = busy - sum(v["cpu_ticks"] for v in lanes.values())
    return dict(seconds=seconds, hz=args.hz, busy_ms_s=busy*rate, residual_ms_s=residual*rate,
                matched=len(common), appeared=len(y)-len(common), gone=len(x)-len(common),
                stable_only=lanes, cpu_ticks=cpu, counters=counters, endpoints=[
                    dict(span_s=s["end"]-s["begin"], memory=memory(t),
                         gauges={k: s[k] for k in GAUGES & s.keys()})
                    for s, t in [(a, x), (b, y)]])


def rows(path, header):
    with open(path, newline="") as stream:
        reader = csv.reader(stream)
        keys = header.split()
        require(next(reader, None) == keys, "wrong CSV header")
        for record in reader:
            require(len(record) == len(keys), "wrong column count")
            yield record


def quantiles(data, levels=(50, 95, 99)):
    ordered = sorted(data)
    return {f"p{q}": ordered[math.ceil(q*len(data)/100)-1] for q in levels} if data else None


def blocks(args):
    require(0 < args.resolution <= args.effect / 3, "insufficient resolution")
    runs = {"AA": [], "AB": []}
    seen = set()
    for phase, block, order, *v in rows(args.csv, "phase block order v1 v2 v3 v4"):
        require(phase in runs and order in {"ABBA", "BAAB"}, "invalid block")
        identity = (phase, int(block))
        require(identity not in seen, "duplicate block")
        seen.add(identity)
        cost = list(map(number, v))
        # In AA, both labels are the same build. Alternate positions as in AB.
        runs[phase].append(sum(x if arm == "A" else -x for x, arm in zip(cost, order))/2)
    require(min(map(len, runs.values())) >= 6, "need >=6 complete blocks per phase")
    sample = runs["AB"]
    rng = random.Random(23)
    boot = sorted(statistics.median(rng.choices(sample, k=len(sample))) for _ in range(5000))
    floor = max(args.effect, max(map(abs, runs["AA"])))
    return dict(cost_A_minus_B=runs, median=statistics.median(sample), floor=floor,
                interval95=[boot[124], boot[4874]], direction=(
                    "lower cost" if boot[124] > floor else
                    "higher cost" if boot[4874] < -floor else "unresolved"))


def probes(args):
    require(args.count > 0 and args.deadline_ms > 0, "invalid plan")
    observations, differences = [], []
    previous = None
    n = 0
    for i, rtt in rows(args.csv, "slot rtt_ms"):
        require(int(i) == n < args.count, "missing, duplicate or unplanned probe")
        n += 1
        if rtt == "timeout":
            previous = None
            continue
        value = number(rtt)
        require(value <= args.deadline_ms, "late completion must be counted as timeout")
        if previous is not None:
            differences.append(abs(value-previous))
        previous = value
        observations.append(value)
    require(n == args.count, "missing planned probes")
    return dict(planned=n, completed=len(observations), timeouts=n-len(observations),
                timeout_floor_ms=args.deadline_ms, success_ms=quantiles(observations),
                max_success_ms=max(observations, default=None), adjacent_pairs=len(differences),
                adjacent_abs_delta_ms=quantiles(differences, (50, 95)))


def energy(args):
    dt = joules = peak = 0
    prev = None
    for t, w in rows(args.csv, "elapsed_s watts"):
        t, w = number(t), number(w)
        if prev is None:
            require(t == 0, "missing start")
        else:
            step = t-dt
            require(0 < step <= args.max_gap, "missing or reversed sample")
            joules += step * (w+prev) / 2
        peak = max(peak, w)
        dt, prev = t, w
    require(dt > 0 and dt == args.duration, "incomplete window")
    return dict(seconds=dt, joules=joules, mean_w=joules/dt, sample_peak_w=peak)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    commands = cli.add_subparsers(required=True)
    for op, inputs, params in [
        (window, ["before", "after"], {"hz": int}),
        (blocks, ["csv"], {"effect": number, "resolution": number}),
        (probes, ["csv"], {"count": int, "deadline_ms": number}),
        (energy, ["csv"], {"duration": number, "max_gap": number}),
    ]:
        parser = commands.add_parser(op.__name__)
        parser.set_defaults(run=op)
        for label in inputs:
            parser.add_argument(label)
        for label, func in params.items():
            parser.add_argument(label, type=func)
    args = cli.parse_args()
    try:
        print(json.dumps(args.run(args), sort_keys=True, indent=2, allow_nan=False, default=float))
    except (OSError, ValueError, csv.Error, OverflowError) as error:
        cli.error(str(error))
