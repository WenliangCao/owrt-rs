"""Host-only CLI and typed API measurements. See the preregistered PLAN."""
import os
import resource
import subprocess as sp
from statistics import median
import time

from differential import calls, pairs

MIX = [
    ("bool", "enabled"), ("uinteger", "30"), ("port", "443"),
    ("or('tcp','udp')", "udp"), ("hostname", "lan.example"),
    ("ipaddr", "2001:db8::1"), ("cidr", "192.0.2.0/24"),
    ("and(integer,range(1,121))", "120"), ("list(ipaddr)", "192.0.2.1 2001:db8::2"),
    ("list(port)", "53 443 8080"), ("network", "wan"), ("or(bool,port)", "66000"),
]
ERE = [("regex('[[:digit:]]+')", "1234"), ("regex('ab[cd]+')", "abce")]
REPEATS = 8
LAUNCHES = 52


def execute(command, data=None):
    result = sp.run(command, input=data, capture_output=True, check=True, timeout=30)
    return result.stdout, result.stderr


def microseconds():
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return round((r.ru_utime + r.ru_stime) * 1_000_000)


def block(jobs):
    start = time.perf_counter_ns()
    cpu = microseconds()
    for argv, data in jobs:
        execute(argv, data)
    return microseconds() - cpu, (time.perf_counter_ns() - start) // 1000


def compare(name, a, b, values):
    """ABBA/BAAB; the two runs of each arm are also the A/A controls."""
    observations = []
    for n in range(REPEATS):
        order = [a, b, b, a] if n % 2 == 0 else [b, a, a, b]
        runs = [block(jobs) for jobs in order]
        observations.append(runs if n % 2 == 0 else [runs[1], runs[0], runs[3], runs[2]])
    drift, changes = [], []
    for first, second, third, fourth in observations:
        for i, j in ((first[0], fourth[0]), (second[0], third[0])):
            drift.append(abs(i - j) * 2 / (i + j))
        changes.append((second[0] + third[0]) / (first[0] + fourth[0]) - 1)
    result = {"units_per_batch": values, "aa": median(drift), "cpu_change": median(changes),
              "resolved": abs(median(changes)) > max(.10, 3 * median(drift)),
              "raw_abba_us": observations}
    for metric, index in (("cpu", 0), ("wall", 1)):
        for arm, slots in (("a", (0, 3)), ("b", (1, 2))):
            points = [row[i][index] / values for row in observations for i in slots]
            result[f"{arm}_{metric}_us"] = [min(points), median(points), max(points)]
    print(name, "A,B cpu us", *(round(result[f"{s}_cpu_us"][1], 4) for s in ("a", "b")),
          "delta %", round(median(changes) * 100, 2), "AA %", round(median(drift) * 100, 2),
          "resolved", result["resolved"], flush=True)
    return result


def memory(plain, metered):
    expected = execute(*plain)
    samples = []
    for _ in range(5):
        out, err = execute(*metered)
        before, sep, line = err.rpartition(b"alloc ")
        if (out, before) != expected or not sep:
            raise ValueError("meter changed behavior")
        fields = [int(n) for n in line.split()]
        if len(fields) != 5 or any(n < 0 for n in fields):
            raise ValueError(f"unavailable host counters: {fields}")
        samples.append(fields)
    return [median(column) for column in zip(*samples)]


def measure(work, published):
    # Apply only to this runner and its children; the core is not reserved.
    if hasattr(os, "sched_getaffinity"):
        os.sched_setaffinity(0, {min(os.sched_getaffinity(0))})
    old, new = work / "stock", work / "native/host"
    counts, results = {}, {}

    def record(label, a, b, n):
        results[label] = compare(label, a, b, n)

    def cli(directory, rows):
        return [([directory / "validate_data", *row], None) for row in rows]

    path = work / "valbench"
    path.write_text("config sample one\n option title 'loaded'\n" +
                    "".join(f"config sample sec{i}\n option title 'v{i}'\n" for i in range(31)))
    if any(c in str(path) for c in "',()\\"):
        raise ValueError("use a plain scratch path")
    schemas = list(calls(published))
    largest = max(schemas, key=len)
    boolean = ["bool", "enabled"]
    lookup = [f"uci('{path}','@sample')", "one"]
    if len(schemas) != 13:
        raise ValueError("declaration inventory changed")
    for row in [*schemas, boolean, lookup]:
        if execute(*cli(old, [row])[0]) != execute(*cli(new, [row])[0]):
            raise ValueError("preflight CLI mismatch")
    for label, row in (("bool", boolean), ("description", largest), ("lookup", lookup)):
        for arm, directory in (("c", old), ("rust", new)):
            counts[f"{label}/{arm}"] = memory(cli(directory, [row])[0],
                                              cli(work / "meter" / arm, [row])[0])
        rows = (schemas * 4 if label == "description" else [row] * LAUNCHES)
        record(label, cli(old, rows), cli(new, rows), LAUNCHES)
    for label, empty, directory in (("startup_c", "empty-dso", old), ("startup_rust", "empty", new)):
        record(label, [([old / empty], None)] * LAUNCHES, cli(directory, [boolean] * LAUNCHES), LAUNCHES)

    def preloaded(directory, n):
        return ([directory / "probe", str(n), "loaded", path], b"")
    loaded = preloaded(new, LAUNCHES)
    if execute(*loaded) != (f"{3 * LAUNCHES}\n".encode(), b""):
        raise ValueError("native context did not resolve the sample")
    counts["preloaded/rust"] = memory(loaded, preloaded(work / "meter/rust", LAUNCHES))
    # A CLI prints text and reopens the file each time; a native caller
    # consumes a typed result. This is intentionally a different API.
    record("lookup_to_preloaded", cli(new, [lookup] * LAUNCHES), [loaded], LAUNCHES)

    for label, rows, repeats in (("mixed", MIX, 8000), ("regex", ERE, 3000)):
        data = pairs(rows)

        def probe(directory, n, reuse=False):
            return ([directory / "probe", str(n), *(["reuse"] if reuse else [])], data)

        c, rust, cached = probe(old, repeats), probe(new, repeats), probe(new, repeats, True)
        if not (execute(*c) == execute(*rust) == execute(*cached)):
            raise ValueError("preflight result checksum mismatch")
        if execute([old / "probe"], data) != execute([new / "probe"], data):
            raise ValueError("preflight result vector mismatch")
        size = len(rows) * repeats
        for arm, directory, reuse in (("c", old, False), ("rust", new, False), ("reuse", new, True)):
            instrument = work / "meter" / ("c" if arm == "c" else "rust")
            counts[f"{label}/{arm}"] = [memory(probe(directory, n, reuse), probe(instrument, n, reuse))
                                       for n in (0, repeats, 2 * repeats)]
        record(label, [c], [rust], size)
        record(label + "_reuse", [rust], [cached], size)
    return {"time": results, "memory": counts}
