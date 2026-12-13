"""Compare release code on one Linux CPU, with identical examples on both sides.

python3 -B tools/audit/measure.py NEW_OUTPUT --cpu 3
Runs no listener. Network-related examples use anonymous UnixStream pairs.
Fresh snapshots and raw measurements are kept in NEW_OUTPUT, not in Git.
"""
import argparse
import csv
import json
import math
import os
from pathlib import Path
import shutil
from statistics import median
import subprocess as sp

from offline import cargo, snapshot

HISTORY = "tools/owrt-tools"
HOST = "tools/benchmark"
CACHE = "components/dnsmasq"
HTTP = "components/httpd"
BUS = "components/ubus"
BROKER = "components/ubusd"

# Empty argument list: process CPU clock, otherwise elapsed-time CSV.
RUNS = {
    "records": ("components/odhcpd", "records_time", []),
    "routes": ("components/netifd", "routes_time", []),
    "dhcp": (CACHE, "dhcp_time", []),
    "dns": (CACHE, "dns_event_time", []),
    "history": (HISTORY, "history_time", []),
    "host": (HOST, "host_paths", []),
    "cache": (CACHE, "cache_paths", []),
    "head": (HTTP, "profile", ["36000", "head_"]),
    "notify": (BROKER, "profile", ["4000", "notify"]),
    "invoke": (BROKER, "profile", ["30000", "invoke"]),
    "lifecycle": (BROKER, "profile", ["120", "lifecycle"]),
    "lookup": (BROKER, "profile", ["900", "lookup"]),
}


def adapt(old, new):
    # Copy only measurement code. Translate calls whose signatures changed.
    for path in [
        f"{HOST}/Cargo.toml", f"{HOST}/Cargo.lock",
        f"{HOST}/examples/host_paths.rs", f"{HOST}/examples/host_heap.rs",
        f"{HOST}/examples/reply_cases/mod.rs", f"{CACHE}/examples/cache_paths.rs",
        f"{HTTP}/examples/profile.rs", f"{BUS}/examples/lookup_memory.rs",
        f"{BROKER}/examples/profile.rs", f"{BROKER}/examples/heap_support/mod.rs",
    ]:
        (old / path).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(new / path, old / path)

    def change(path, before, after):
        src = (old / path).read_text()
        if src.count(before) != 1:
            raise ValueError((path, before))
        (old / path).write_text(src.replace(before, after))

    for name in ["host_paths", "host_heap"]:
        change(f"{HOST}/examples/{name}.rs", ".fields_view()", ".fields()")
    change(f"{BROKER}/examples/profile.rs", "obj::Signature::Existing(TYPE)", "TYPE")
    change(f"{HTTP}/examples/profile.rs", "heads.read_peeked(black_box(bytes), true)",
           "heads.read_request(&mut BufReader::new(Cursor::new(black_box(bytes))), true, None)")


def dhcp_workload(crate):
    from check_dns import install_dhcp
    install_dhcp(crate)
    for n in (6, 150, 1024):
        (crate / f"hosts-{n}").write_text("".join(
            f"02:00:00:00:{i // 250:02x}:{i % 250 + 1:02x},10.0.{i // 250}.{i % 250 + 1},host-{i}\n"
            for i in range(n)))
        (crate / f"opts-{n}").write_text("".join(
            f"option:domain-name,domain-{i}.test\n" for i in range(n)))


def executable(root, crate, example):
    return root / crate / "target/release/examples" / example


def sample(data, args):
    rows = {}
    if args:
        for row in csv.DictReader(data.splitlines()):
            name = row["stage"]
            if name in rows or row["iterations"] != args[0] or args[1] not in name:
                raise ValueError(row)
            rows[name] = int(row["iterations"]), float(row["ns_per_op"])
    else:
        for line in data.splitlines():
            name, rounds, ns, _ = line.split()
            if name in rows:
                raise ValueError(line)
            rows[name] = int(rounds), int(ns) / int(rounds)
    if not rows or any(n <= 0 or not math.isfinite(t) or t <= 0 for n, t in rows.values()):
        raise ValueError("empty or invalid sample")
    return rows


def measure(output, roots, cpu, group, writer):
    crate, example, args = RUNS[group]
    baseline = None
    observations = {}
    for i in range(9):
        for name in (["old", "new"] if i % 2 == 0 else ["new", "old"]):
            exe = executable(roots[name], crate, example)
            data = sp.check_output(["taskset", "-c", str(cpu), exe, *args], text=True, timeout=300)
            (output / f"{group}-{i}-{name}.txt").write_text(data)
            rows = sample(data, args)
            shape = {key: count for key, (count, _) in rows.items()}
            if baseline is None:
                baseline = shape
                observations = {key: {"old": [], "new": []} for key in rows}
            if shape != baseline:
                raise ValueError((group, "different rows or iteration counts"))
            for key, (_, ns) in rows.items():
                observations[key][name].append(ns)

    def stats(seq):
        mid = median(seq)
        return f"{mid:.2f}", f"{median(abs(v - mid) for v in seq):.2f}"

    for key, pair in observations.items():
        old, new = pair["old"], pair["new"]
        wins = sum(a > b for a, b in zip(old, new, strict=True))
        writer.writerow([group, key, baseline[key], *stats(old), *stats(new), wins])


def compare_report(tree):
    rows = [{"z": i, "中": {"z": "😀\n", "a": [[], {}, False, None]},
             "é": {"k": "\0\x7f", "b": 1}, "a": "ascii"} for i in range(256)]
    styles = [{}, {"indent": 2}, {"indent": 2, "ensure_ascii": False},
              {"sort_keys": True, "separators": (",", ":")}]
    expected = "".join(json.dumps(rows, **style) + "\n" for style in styles).encode()
    data = sp.check_output([executable(tree, HISTORY, "history_time"), "--verify-json"], timeout=60)
    if data != expected:
        raise ValueError("different JSON report bytes")
    print(len(data), "report bytes checked against Python", flush=True)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("output", type=Path)
    p.add_argument("--candidate", default="HEAD")
    p.add_argument("--cpu", type=int, default=min(os.sched_getaffinity(0)))
    p.add_argument("--groups", nargs="+", choices=list(RUNS), default=list(RUNS))
    args = p.parse_args()
    if os.environ.get("CARGO_BUILD_TARGET") or os.environ.get("CARGO_TARGET_DIR"):
        raise ValueError("native default target directories required")
    if args.cpu not in os.sched_getaffinity(0) or len(set(args.groups)) != len(args.groups):
        raise ValueError("invalid CPU or repeated group")
    out = args.output.resolve()
    out.mkdir()
    roots = {name: out / name for name in ["old", "new"]}
    paths = ["components", HOST]
    if "history" in args.groups:
        paths.extend([HISTORY, "docs/history/commit-map-20261020.txt"])
    for name, rev in [("old", "v0.4.1"), ("new", args.candidate)]:
        print(name, snapshot(roots[name], rev, *paths), flush=True)
    adapt(roots["old"], roots["new"])
    build = {(RUNS[g][0], RUNS[g][1]) for g in args.groups}
    memory = [(HOST, "host_heap"), (BUS, "lookup_memory")] if "host" in args.groups else []
    if "history" in args.groups:
        memory.append((HISTORY, "history_heap"))
    if "records" in args.groups:
        import check_records
        memory.append(("components/odhcpd", "records_heap"))
        for tree in roots.values():
            check_records.install(tree)
        check_records.compare(roots)
    if "routes" in args.groups:
        import check_records
        memory.append(("components/netifd", "routes_heap"))
        for tree in roots.values():
            check_records.install_routes(tree)
        check_records.compare(roots, "netifd", "routes")
    if "dhcp" in args.groups:
        memory.append((CACHE, "dhcp_heap"))
        for tree in roots.values():
            dhcp_workload(tree / CACHE)
    if "dns" in args.groups:
        from check_dns import install_events
        memory.append((CACHE, "dns_event_heap"))
        for tree in roots.values():
            install_events(tree / CACHE)
    for name, tree in roots.items():
        if "history" in args.groups:
            examples = tree / HISTORY / "examples"
            examples.mkdir(exist_ok=True)
            # Exercise the original projection for the two native latency
            # callers without needing any of their process or run machinery.
            stats = tree / HISTORY / "src/bench/stats.rs"
            if "fn mean_samples(" not in stats.read_text():
                caller = (tree / HISTORY / "src/bench/candidate.rs").read_text()
                line = "let ints: Vec<Num> = samples.iter().map(|&value| Num::Int(value)).collect();"
                if caller.count(line) != 1 or "mean(&ints)?" not in caller:
                    raise ValueError("latency projection changed")
                with stats.open("a") as f:
                    f.write("\npub fn mean_samples(samples: &[i64]) -> Result<Num> {\n")
                    f.write(line + "\nmean(&ints)\n}\n")
            for src in ["history_time.rs", "history_heap.rs"]:
                shutil.copyfile(Path(__file__).with_name(src), examples / src)
        for crate, example in sorted(build.union(memory)):
            cargo(tree / crate, "build", "--quiet", "--release", "--example", example)
        if "history" in args.groups:
            compare_report(tree)
            sp.run([executable(tree, HISTORY, "history_time"), "--verify-map"],
                   check=True, timeout=180)
        for crate, example in memory:
            data = sp.check_output([executable(tree, crate, example)], timeout=60)
            (out / f"{example}-{name}.csv").write_bytes(data)
    with (out / "summary.csv").open("w", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(["group", "stage", "iterations", "old_ns", "old_mad_ns",
                         "new_ns", "new_mad_ns", "new_faster_of_9"])
        for group in args.groups:
            measure(out, roots, args.cpu, group, writer)
            f.flush()
            print(group, "done", flush=True)


if __name__ == "__main__":
    main()
