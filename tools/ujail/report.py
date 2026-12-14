#!/usr/bin/env python3
"""Check all receipts, including ordered, missing and contradictory markers."""
import argparse
import json
from pathlib import Path
import re

from score import schedule, score

COMMON = """h o p F s wpad ntpd dnsmasq network-user ntp-user files creds
root-ro seccomp optional alias join reap-ready-USR1 reap-ready-TERM
reap-ignore-TERM user-map extroot oci tmp-overlay persistent-overlay"""
RUST = """joined-root pidfile-ready-USR1 pidfile-ready-TERM pidfile-ignore-TERM
pid-quota-0 pid-retry-0 pid-quota-1 pid-retry-1
fd static-filter repeat-layer relative lower-unchanged oci-hooks hookfail-clean
timeout-clean missing-clean unrelated-clean noexec-clean noexec-hook invalid-clean
reserved cancel-setup gated start running duplicate-start kill release
device-control restrictions private-sysctl benchmark"""
REFUSED = """no-policy bad-caps conflicting-caps bad-filter bad-user bad-join conflict miss-required
busy-pid unavailable-console unavailable-net incomplete hookfail timeout missing
unrelated noexec invalid cgroup-owner no-bus"""
CLI = {
    "hostapd": "1 hostapd v2.12-devel",
    "wpa_supplicant": "0 wpa_supplicant v2.12-devel",
    "ntpd": "0 BusyBox v1.37.0 (2026-10-17 21:45:38 UTC) multi-call binary.",
    "dnsmasq": "0 dnsmasq: syntax check OK.",
}
NETWORK = ["observed " + step for step in
           "console_set netns_updown add add reload netns_updown delete delete".split()]
TESTS = {"platform": 20, "ubus": 89, "ujail": 21}


def need(predicate, msg):
    if not predicate:
        raise ValueError(msg)


def expected(layout):
    common = dict.fromkeys(COMMON.split(), "0")
    common.update({
        "writeback": "ok", "exit": "37", "ready-USR1": "42", "ready-TERM": "43",
        "ignore-TERM": "9", "procd": "service", "user-proc-denied": "1", "lower-intact": "intact",
    })
    native = {**common, **dict.fromkeys(RUST.split(), "0"),
              **dict.fromkeys(REFUSED.split(), "rejected"),
              "preserve": "shared", "wait-owner": "27", "pids-limit": "4",
              "mem-limit": "16777216", "high": "12582912", "cpu": "39",
              "oom": "40", "member": "child", "wait": "42"}
    stock = layout["elf"]["C"]["sha256"]
    package = {**dict.fromkeys("initial still-stock restored no-clobber".split(), stock),
               **dict.fromkeys(("bad-recovery busy activation native-smoke restore "
                                "stock-smoke symlink").split(), "0"),
               "activated": layout["elf"]["native"]["sha256"]}
    return {"package": package, "c": common, "rust": native}


def lab(lines, layout, only=False):
    records = {tag: {} for tag in ("package", "c", "rust")}
    entries = {"c": {}, "rust": {}}
    memory = {}
    hooks = []
    track = False
    for line in lines:
        if line.startswith("PASS "):
            _, tag, name, value = line.split()
            need(tag in records and name not in records[tag], f"unexpected/repeated: {line}")
            if name == "member":
                need(int(value) > 1, "invalid member PID")
                value = "child"
            records[tag][name] = value
        if line.startswith("CLI "):
            _, tag, name, value = line.split(" ", 3)
            need(tag in entries and name not in entries[tag], f"duplicate CLI: {line}")
            entries[tag][name] = value
        if line.startswith("MEM "):
            _, tag, *items = line.split()
            need(tag not in memory, "duplicate memory sample")
            numbers = {k: int(v) for k, v in (s.split(":") for s in items)}
            need(numbers["fds"] > 0 and numbers.get("Rss", numbers.get("VmRSS", 0)) > 0,
                 f"missing memory sample: {line}")
            memory[tag] = numbers
        if line == "RUN rust oci-hooks":
            track = True
        if line == "PASS rust oci-hooks 0":
            track = False
        if track and line.startswith("HOOK-"):
            hooks.append(line[5:])
    need(hooks == "createRuntime createContainer startContainer poststart poststop".split(),
         "missing or out-of-order hooks")
    expect = expected(layout)
    if only:
        need([s for s in lines if s.startswith("ONLY ")] ==
             ["ONLY " + layout["elf"]["native"]["sha256"]], "native-only entry mismatch")
        expect["c"] = {}
        expect["package"] = {}
        del expect["rust"]["benchmark"]
    need(list(memory) == (["rust"] if only else ["c", "rust"]), "missing memory records")
    for tag, targets in expect.items():
        diff = set(records[tag].items()) ^ set(targets.items())
        need(not diff, f"wrong {tag} observations: {sorted(diff)}")
    need(entries == {"c": {} if only else CLI, "rust": CLI}, "release entry mismatch")
    if only:
        return len(records["rust"])
    bench = score(lines)
    need(bench["mount"]["wall_us"]["baseline"] > bench["caps"]["wall_us"]["baseline"],
         "positive control: mount stage not distinguishable")
    return {"checks": {k: len(v) for k, v in records.items()}, "idle": memory,
            "benchmark": bench, "schedule": schedule(lines)}


def units(rows):
    observed = {}
    current = None
    for row in rows:
        if row.startswith("TEST "):
            current = row.split()[1]
            need(current not in observed, f"duplicate test suite {current}")
        if match := re.match(r"test result: ok\. (\d+) passed; 0 failed; (\d+) ignored; "
                             r"0 measured; 0 filtered out;", row):
            n, ignored = map(int, match.groups())
            need(current in TESTS and n >= TESTS[current] and ignored == int(current == "ujail"),
                 f"unexpected suite counts {current}: {row}")
            observed[current] = n
    need(list(observed) == list(TESTS), "missing test suite")
    need([r for r in rows if r.startswith("RESULT ")] == [f"RESULT {k} 0" for k in TESTS],
         "missing or failed unit receipt")
    return observed


def allocation(rows):
    results = {}
    for row in rows:
        if row.startswith("ALLOC "):
            _, tag, case, run, status, label, n, size = row.split()
            key = f"{tag}:{case}"
            values = results.setdefault(key, [])
            need(status == "0" and label == "DIRECT" and int(run) == len(values) + 1 and
                 int(n) > 0 and int(size) > 0, f"bad allocation row: {row}")
            values.append([int(n), int(size)])
    need(sorted(results) == [f"{t}:{case}" for t in "cr" for case in ["aliases", "caps", "mount"]]
         and all(len(v) == 3 for v in results.values()), "incomplete count controls")
    return results


def validate(logs, layout):
    for name, end in [("lab", "LAB_DONE 0"), ("only", "LAB_DONE 0"), ("unit", "UNIT_DONE"),
                      ("network", "NET_DONE 0 0 0"), ("counts", "COUNT_DONE")]:
        rows = logs[name]
        need([r for r in rows if r.startswith(end.split()[0])] == [end], f"unfinished {name}")
        need(not any("Kernel panic" in r or r.startswith(("FAIL ", "BUG:", "Oops:")) for r in rows),
             f"failure in {name}")
    need([r for r in logs["network"] if r.startswith(("observed ", "PEER_"))]
         == (NETWORK + ["PEER_DONE"]) * 2, "network sequence mismatch")
    need(logs["elf"].count("ELF_DIFF 173 430") == 1 and
         any("1 passed; 0 failed; 0 ignored;" in r for r in logs["elf"]),
         "missing readelf receipt")
    return {**lab(logs["lab"], layout), "units": units(logs["unit"]),
            "native_only": lab(logs["only"], layout, only=True),
            "allocation": allocation(logs["counts"])}


def sensitivity(logs, layout):
    cases = [
        ("only", "PASS rust pid-quota-1 ", None), ("lab", "PASS rust pid-retry-0 ", None),
        ("only", "PASS rust restrictions ", None), ("lab", "PASS rust private-sysctl ", None),
        ("only", "ONLY ", None), ("only", "PASS rust procd ", None),
        ("lab", "PASS rust static-filter", None), ("lab", "PASS c files", None),
        ("lab", "PASS rust oci 0", "PASS rust oci 1"), ("lab", "PASS package restore ", None),
        ("lab", "HOOK-startContainer", "HOOK-createContainer"),
        ("lab", "CLI c dnsmasq", None), ("lab", "BENCH aliases 4 C ", None),
        ("lab", "LAB_DONE", "LAB_DONE 1"), ("unit", "RESULT ubus", "RESULT ubus 1"),
        ("network", "observed reload", "observed add"),
        ("counts", "ALLOC c caps 1", None), ("elf", "ELF_DIFF", None),
    ]
    for name, prefix, replacement in cases:
        rows = list(logs[name])
        i = next(i for i, row in enumerate(rows) if row.startswith(prefix))
        rows[i] = replacement if replacement else ""
        try:
            validate({**logs, name: rows}, layout)
        except ValueError:
            continue
        raise ValueError(f"verifier missed control: {name} {prefix}")
    # Swap the first two warm-ups of different cases. Per-case order,
    # samples and medians are untouched; only the global schedule is wrong.
    rows = list(logs["lab"])
    a, b = [next(i for i, row in enumerate(rows) if row.startswith("BENCH " + key + " 0 "))
            for key in ("caps", "mount")]
    rows[a], rows[b] = rows[b], rows[a]
    try:
        validate({**logs, "lab": rows}, layout)
    except ValueError as exc:
        need(str(exc) == "unexpected cross-case schedule", "wrong reason for schedule rejection")
        return len(cases) + 1
    raise ValueError("verifier missed cross-case reordering")


def receipt(directory):
    logs = {k: (directory / (k + ".log")).read_text().splitlines()
            for k in ["lab", "only", "unit", "network", "counts", "elf"]}
    layout = json.loads((directory / "layout.json").read_text())
    summary = validate(logs, layout)
    summary["mutation_controls"] = sensitivity(logs, layout)
    return summary


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("directory", type=Path)
    print(json.dumps(receipt(p.parse_args().directory), indent=2, sort_keys=True))
