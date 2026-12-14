#!/usr/bin/env python3
"""Committed seven-round ABBA benchmark; see docs/reviews/native-uclient/PLAN.md."""

import argparse
import hashlib
import json
from pathlib import Path
import platform
import re
import ssl
import sys
from statistics import median
import subprocess as sp
import tempfile

from fixture import certificates, reply, require, serve

ROOT = Path(__file__).resolve().parents[2]
ENV = {"LC_ALL": "C"}
ORDER = ["ABBA", "BAAB", "ABBA", "BAAB", "ABBA", "BAAB", "ABBA"]
METRICS = ["cpu_us", "elapsed_ns", "rss_kib"]
CASES = ["launch", "get4k", "get4m", "chunk4m", "post4m", "post4k", "tls4k", "tls4m"]
BLOCK = bytes(range(256)) * 16
LARGE = BLOCK * 1024
CHUNKED = (
    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
    + (b"1000\r\n" + BLOCK + b"\r\n") * 1024
    + b"0\r\n\r\n"
)


def summarize(raw, index):
    # Seven paired observations. Never pool different payload classes.
    samples = {"A": [], "B": []}
    variation = {"A": [], "B": []}
    paired, relative = [], []
    for order, row in zip(ORDER, raw, strict=True):
        sides = {}
        for side in samples:
            a, b = [obs[index] for which, obs in zip(order, row, strict=True) if which == side]
            samples[side].extend((a, b))
            sides[side] = (a + b) / 2
            variation[side].append(abs(a - b) / max(1, sides[side]))
        delta = sides["B"] - sides["A"]
        paired.append(delta)
        relative.append(delta / max(1, sides["A"]))
    effect = median(relative)
    # On a virtualized host wait4 may report zero child CPU even when
    # monotonic elapsed and RSS are nonzero. Keep the sample, but never
    # attribute a direction to a metric with missing resolution.
    below_resolution = sum(n == 0 for v in samples.values() for n in v)
    resolved = (
        not below_resolution
        and all(n * effect > 0 for n in relative)
        and abs(effect) > 0.10
        and max(median(v) for v in variation.values()) < abs(effect) / 3
    )
    return dict(
        c=median(samples["A"]),
        rust=median(samples["B"]),
        delta=median(paired),
        pct=round(100 * effect, 3),
        max_median_AA_pct=round(100 * max(median(v) for v in variation.values()), 3),
        zero_readings=below_resolution,
        resolved=resolved if index < 2 else None,
    )


def footprint(exe, args, status, preload):
    result = sp.run(
        ["wget", *args],
        executable=exe,
        env=dict(ENV, LD_PRELOAD=str(preload)),
        input=b"",
        stdout=sp.DEVNULL,
        stderr=sp.PIPE,
        timeout=25,
    )
    require(result.returncode == status, "instrumented exit")
    text = re.sub(rb"\x1b\[[\d;]*m", b"", result.stderr).decode("ascii")
    match = re.search(r"heap total: (\d+), heap peak: (\d+)", text)
    calls = re.findall(r"\b(?:malloc|calloc|realloc)\|\s+(\d+)\s+\d+\s+(\d+)", text)
    require(
        match and len(calls) == 3 and all(int(failed) == 0 for _, failed in calls),
        "glibc meter unavailable",
    )
    return dict(
        heap_total_B=int(match[1]), heap_peak_B=int(match[2]), calls=sum(int(n) for n, _ in calls)
    )


def guest_counts(qemu, root, exe, args, status, expected):
    # QEMU's own guest event log, not host ptrace. Count writes to a
    # checked stdout pipe, not to the /dev/null sink in the timed series.
    result = sp.run(
        [qemu, "-L", root, "-0", "wget", "-strace", exe, *args],
        env=ENV,
        input=b"",
        stdout=sp.PIPE,
        stderr=sp.PIPE,
        timeout=45,
    )
    require(result.returncode == status and result.stdout == expected, "guest observed bytes/exit")
    calls = re.findall(rb"\bwrite(?:v)?\(1,.*?\)\s*=\s*(\d+)", result.stderr)
    require(sum(map(int, calls)) == len(expected), "guest write accounting")
    ca = [
        line for line in result.stderr.splitlines() if b"open" in line and b"/etc/ssl/certs" in line
    ]
    return dict(
        stdout_writes=len(calls),
        system_ca_opens=len(ca),
        bundle_opens=sum(b"ca-certificates.crt" in line for line in ca),
    )


def run(control, host, guest, root, qemu, meter, libmemusage, work, context, store):
    inputs = work / "post.bin"
    posts = {"post4m": LARGE, "post4k": BLOCK}
    bodies = {
        "launch": b"",
        "get4k": BLOCK,
        "get4m": LARGE,
        "chunk4m": LARGE,
        "post4m": b"ok",
        "post4k": b"ok",
        "tls4k": BLOCK,
        "tls4m": LARGE,
    }
    wires = {k: reply(v) if k != "chunk4m" else CHUNKED for k, v in bodies.items()}
    active = "launch"

    def route(request):
        return wires[active]

    def check_peer(srv):
        require(len(srv.log) == int(active != "launch"), "unexpected requests")
        if srv.log:
            item = srv.log.pop()
            require(
                item.path == b"/download"
                and (item.method, item.body)
                == ((b"POST", posts[active]) if active in posts else (b"GET", b"")),
                "request bytes did not match",
            )

    output = {}
    for active in CASES:
        secure = active.startswith("tls")
        with serve(route, tls=context if secure else None) as srv:
            status = 1 if active == "launch" else 0
            base = srv.base.replace("127.0.0.1", "localhost") if secure else srv.base
            urls = [] if active == "launch" else ["-q", base + "/download", "-O", "/dev/null"]
            if active in posts:
                inputs.write_bytes(posts[active])
                urls[:0] = ["--post-file", str(inputs)]
            if secure:
                urls[:0] = ["--ca-certificate", str(store)]
            actual = urls[:-1] + ["-"] if urls else []
            expected = bodies[active]
            # Independent exact-byte preflight before discarding timed output.
            for exe in [control, host]:
                result = sp.run(
                    ["wget", *actual], executable=exe, env=ENV, capture_output=True, timeout=15
                )
                require(
                    result.returncode == status and result.stdout == expected, "payload preflight"
                )
                check_peer(srv)
            raw = []
            for order in ORDER:
                row = []
                for side in order:
                    exe = control if side == "A" else host
                    run = sp.run(
                        [meter, exe, *urls],
                        env=ENV,
                        stdout=sp.PIPE,
                        stderr=sp.DEVNULL,
                        check=True,
                        timeout=25,
                    )
                    rc, *metrics = map(int, run.stdout.split())
                    require(
                        rc == status and len(metrics) == 3 and min(metrics) >= 0 and metrics[1] > 0,
                        (active, side, "wait4 sample", rc, metrics),
                    )
                    check_peer(srv)
                    row.append(metrics)
                raw.append(row)
            diagnostic = {}
            for label, exe, arm in [
                ("control", control, root / "bin/uclient-fetch"),
                ("native", host, guest),
            ]:
                allocations = footprint(exe, urls, status, libmemusage)
                check_peer(srv)
                counts = guest_counts(qemu, root, arm, actual, status, expected)
                check_peer(srv)
                diagnostic[label] = dict(**allocations, **counts)
            output[active] = dict(
                summary={name: summarize(raw, i) for i, name in enumerate(METRICS)},
                diagnostic=diagnostic,
                raw=raw,
            )
            print(
                json.dumps({active: output[active]}, separators=(",", ":")),
                file=sys.stderr,
                flush=True,
            )
    return output


def compare(args):
    with tempfile.TemporaryDirectory(prefix="uclient-bench-") as d:
        work = Path(d)
        meter = work / "time"
        sp.run(
            [
                "cc",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-O2",
                Path(__file__).with_name("wait4.c"),
                "-o",
                meter,
            ],
            check=True,
        )
        host = ROOT / "components/uclient/target/release/uclient-fetch"
        suite = ROOT / "components/uclient/shared/target/release/httpd-rs"
        report = dict(
            order=ORDER,
            columns=METRICS,
            machine=platform.machine(),
            host_libc=platform.libc_ver(),
            control_sha256=hashlib.sha256(args.control.read_bytes()).hexdigest(),
        )
        context, _, _ = certificates(work / "pki")
        context.maximum_version = context.minimum_version = ssl.TLSVersion.TLSv1_2
        context.set_ciphers("ECDHE-RSA-AES128-GCM-SHA256")
        for name, exe in [("shared", suite), ("separate", host)]:
            print(name, file=sys.stderr, flush=True)
            arm = exe.parents[1] / "aarch64-unknown-linux-musl/release" / exe.name
            report[name] = run(
                args.control.resolve(),
                exe,
                arm,
                args.root.resolve(),
                args.qemu.resolve(),
                meter,
                args.memusage.resolve(),
                work,
                context,
                work / "pki/ca.crt",
            )
        return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for key in ["control", "root", "qemu"]:
        p.add_argument("--" + key, type=Path, required=True)
    p.add_argument(
        "--memusage", type=Path, default=Path("/usr/lib/x86_64-linux-gnu/libmemusage.so")
    )
    print(json.dumps(compare(p.parse_args()), separators=(",", ":")))
