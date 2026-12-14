#!/usr/bin/env python3
"""Host CGI differential, resource measurements and competing digest prototype."""
import argparse
from dataclasses import dataclass
from functools import partial
import hashlib
import json
import os
from pathlib import Path
import platform
import resource
import statistics
import subprocess as sp
import tempfile
import time
from urllib.parse import urlencode

from build import build, check, sha, SOURCE_SHA

MULTI = "multipart/form-data; boundary=----fixture"
FORM = "application/x-www-form-urlencoded"


def pattern(n):
    return (bytes(range(251)) * ((n + 250) // 251))[:n]


def multipart(path, data, sid=b"fixture", mode=b"640"):
    fields = [("sessionid", sid), ("filename", os.fsencode(path))]
    if mode is not None:
        fields.append(("filemode", mode))
    fields.append(("filedata", data))
    out = bytearray()
    for name, value in fields:
        out.extend(f'------fixture\r\nContent-Disposition: form-data; name="{name}"'.encode())
        if name == "filedata":
            out.extend(b'; filename="browser.bin"\r\nContent-Type: application/octet-stream')
        out.extend(b"\r\n\r\n" + value + b"\r\n")
    return bytes(out) + b"------fixture--\r\n"


def encoded(**fields):
    return urlencode(dict(sessionid="fixture", **fields)).encode()


@dataclass(frozen=True)
class Request:
    entry: str
    body: bytes
    ctype: str = FORM
    length: int | None = None


def cpu():
    u = resource.getrusage(resource.RUSAGE_CHILDREN)
    return u.ru_utime + u.ru_stime


def invoke(out, variant, request, metered=False, *, runner=None):
    length = request.length if request.length is not None else len(request.body)
    env = {"CONTENT_TYPE": request.ctype, "CONTENT_LENGTH": str(length),
           "TZ": "UTC", "PATH": "/bin:/usr/bin", "LC_ALL": "C"}
    if runner:
        # Only the actual C/Rust helper under test is emulated. The fixed
        # producer and BusyBox run on the host after execve. Do not mix
        # these costs into either the host benchmark or the guest trace.
        check(not metered, "no mixed-architecture measurements")
        proc = sp.run([*runner, "-0", "cgi-" + request.entry, out / variant],
                      input=request.body, capture_output=True, env=env, cwd=out, timeout=60)
        check(proc.returncode in (0, 255) and not proc.stderr, proc.stderr[:200])
        return (proc.returncode, proc.stdout), None
    wall = time.monotonic_ns()
    started = cpu()
    proc = sp.run(["cgi-" + request.entry], executable=out / variant,
                  input=request.body, capture_output=True, env=env, cwd=out, timeout=30)
    timing = [round((cpu()-started)*1e6), round((time.monotonic_ns()-wall)/1000)]
    if metered:
        rows = [line.split() for line in proc.stderr.decode().splitlines()]
        counters = {row[0]: list(map(int, row[1:])) for row in rows}
        check(len(rows) == 2 and len(counters.get("alloc", [])) == 5
              and len(counters.get("io", [])) == 3, f"missing counters: {rows}")
        metrics = counters["alloc"] + counters["io"]
        forks = {"upload": 2, "backup": 1, "exec": 1, "download": 0}
        expected = forks[request.entry] if variant == "c-meter" else 0
        check(metrics[5] == expected, f"unexpected direct forks: {metrics[5]}")
    else:
        check(not proc.stderr, f"unexpected stderr: {proc.stderr[:160]}")
        metrics = timing
    check(proc.returncode in (0, 255), f"unexpected status {proc.returncode}")
    return (proc.returncode, proc.stdout), metrics


def differential(out, extra, call=invoke):
    target = out / "target"
    probe = str(out / "probe")
    counts = dict(upload=0, download=0, backup=0, exec=0)

    def compare(req, status, expected=None):
        pair = [call(out, v, req)[0] for v in ("c", "rust")]
        check(pair[0] == pair[1], f"{req.entry} mismatch: {[p[1][:260] for p in pair]}")
        code, reply = pair[0]
        check(reply.startswith(f"Status: {status} ".encode()), reply[:128])
        if expected is not None:
            check(code == 0 and reply.split(b"\r\n\r\n", 1)[1] == expected, reply[:100])
        counts[req.entry] += 1

    def verify_upload(path, n, mode):
        data = pattern(n)
        request = Request("upload", multipart(path, data, mode=mode), MULTI)
        replies = []
        for v in ("c", "rust", "reread"):
            path.write_bytes(b"previous")
            result, _ = call(out, v, request)
            replies.append(result)
            check(result[0] == 0, f"{v} upload status: {result[0]}")
            obj = json.loads(result[1].split(b"\r\n\r\n", 1)[1])
            check(obj == {"size": n, "checksum": hashlib.md5(data, usedforsecurity=False).hexdigest(),
                          "sha256sum": hashlib.sha256(data).hexdigest()}, (v, obj))
            check(path.read_bytes() == data and (path.stat().st_mode & 0o777) ==
                  (int(mode, 8) if mode else 0o600), f"{v} publication mismatch")
        check(replies.count(replies[0]) == 3, "upload wire response")
        counts["upload"] += 1

    for n in (1, 55, 56, 63, 64, 65, 4095, 4096, 4097, 8191, 8192, 8193, 65537, 4194304):
        verify_upload(target, n, None if n % 2 else b"640")
    check(target.parent.stat().st_dev != extra.parent.stat().st_dev, "need a second scratch mount")
    verify_upload(extra, 65537, b"600")
    compare(Request("upload", b"", FORM), 200)
    compare(Request("upload", multipart(target, b""), MULTI), 200)
    compare(Request("upload", multipart(target, b"x", sid=b"denied"), MULTI), 200)
    for n in (0, 1, 4096, 65537, 4194304):
        data = pattern(n)
        target.write_bytes(data)
        compare(Request("download", encoded(path=target)), 200, data)
        compare(Request("download", encoded(path=f"{out}/./target", filename="report (1).bin",
                                             mimetype="text/plain; charset=utf-8")), 200, data)
    compare(Request("download", encoded(path=target, filename="bad/name")), 400)
    compare(Request("download", encoded(path=target, mimetype="foo:bar")), 400)
    target.unlink()
    compare(Request("download", encoded(path=target)), 404)
    compare(Request("download", encoded(path=out/"not-in-grant")), 403)
    compare(Request("exec", encoded(command=f"{probe} exact")), 200, b"exact\0")
    compare(Request("exec", encoded(command=f"{probe} \t foo\\ bar   baz\\\\a", stderr=1)),
            200, b"foo bar\0baz\\a\0stderr")
    compare(Request("exec", encoded(command=f"{probe} ABC", stderr="01", filename="a.txt",
                                    mimetype="application/octet-stream")), 200, b"ABC\0")
    compare(Request("exec", encoded(command=f"{probe} ".encode() + b"\xff")), 200, b"\xff\0")
    compare(Request("exec", encoded(command=str(out/"not-a-command"))), 404)
    compare(Request("exec", encoded(command=" ")), 400)
    compare(Request("exec", encoded()), 400)
    compare(Request("backup", encoded()), 200, b"fixture\0archive")
    for entry in ("download", "backup", "exec"):
        for body, status in [(b"unused=1", 403), (b"sessionid=no", 403),
                             (b"sessionid=%ZZ", 400), (b"", 400)]:
            compare(Request(entry, body), status)
        compare(Request(entry, encoded(), length=131072), 400)
        compare(Request(entry, encoded(), length=200), 400)
        compare(Request(entry, encoded(), ctype="application/json"), 400)
    return counts


def producer_identity(out):
    result = {}
    for entry, body in [("backup", encoded()), ("exec", encoded(command=str(out / "probe")))]:
        env = {"CONTENT_TYPE": FORM, "CONTENT_LENGTH": str(len(body)), "PROBE_PID": "1",
               "TZ": "UTC", "LC_ALL": "C", "PATH": "/bin:/usr/bin"}
        result[entry] = {}
        for variant in ("c", "rust"):
            with sp.Popen(["cgi-" + entry], executable=out / variant, stdin=sp.PIPE,
                          stdout=sp.PIPE, stderr=sp.PIPE, cwd=out, env=env) as proc:
                try:
                    reply, err = proc.communicate(body, timeout=10)
                except sp.TimeoutExpired:
                    proc.kill()
                    proc.wait()
                    raise
                check(not err and proc.returncode == 0 and reply.startswith(b"Status: 200 OK"),
                      "producer failed")
                same = int(reply.split(b"\r\n\r\n", 1)[1]) == proc.pid
                check(same == (variant == "rust"), "unexpected extra producer")
                result[entry][variant] = same
    return result


def measure(out, req, pair, accepted=True, *, repeats=1):
    expected = invoke(out, pair[0], req)[0]
    code, status = (0, b"Status: 200 OK") if accepted else (255, b"Status: 400 ")
    check(expected[0] == code and expected[1].startswith(status), "failed baseline")
    check(b'"failure"' not in expected[1][:200], "upload failed")

    def once(label):
        totals = [0, 0]
        for _ in range(repeats):
            answer, times = invoke(out, label, req)
            check(answer == expected, "measurement response drift")
            for i, t in enumerate(times):
                totals[i] += t
        return totals

    def stats(i):
        blocks = [[trial[i] for trial in block] for block in raw]
        changes = [100 * ((b + c) / (a + d) - 1) for a, b, c, d in blocks]
        noise = max(5, *(statistics.median(abs(100 * (r[a]/r[b] - 1)) for r in blocks)
                         for a, b in ((0, 3), (1, 2))))
        delta = statistics.median(changes)
        return {"medians_us": [statistics.median(n for r in blocks for n in r[ix])
                               for ix in (slice(None, None, 3), slice(1, 3))],
                "delta_pct": round(delta, 2), "noise_pct": round(noise, 2),
                "direction": "unresolved" if abs(delta) <= noise else
                    "higher" if delta > 0 else "lower"}

    once(pair[1])
    raw = [[once(v) for v in (*pair, *reversed(pair))] for _ in range(7)]
    data = {"pair": pair, "raw_cpu_wall_us": raw, "cpu": stats(0), "wall": stats(1)}
    if repeats == 1 and req.entry in ("upload", "download") and pair[0] == "c":
        data["calls_bytes_rss_pss_hwm_forks_pssAnon_pssFile"] = {}
        for label in pair:
            rows = []
            for _ in range(3):
                answer, row = invoke(out, label + "-meter", req, True)
                check(answer == expected, f"{label} metered behavior")
                rows.append(row)
            data["calls_bytes_rss_pss_hwm_forks_pssAnon_pssFile"][label] = rows
    return data


def launch_control(out):
    # Diagnostic added after observing noisy short-process results. No ACL
    # query, file I/O, digest or producer: just startup and a CGI error.
    return measure(out, Request("exec", b""), ("c", "rust"), accepted=False)


def benchmarks(out):
    target = out / "target"
    results = {}
    for n in (4096, 4194304):
        req = Request("upload", multipart(target, pattern(n)), MULTI)
        results[f"upload_{n}"] = measure(out, req, ("c", "rust"))
        results[f"inline_{n}"] = measure(out, req, ("reread", "rust"))
        results[f"download_{n}"] = measure(out, Request("download", encoded(path=target)), ("c", "rust"))
    results["backup"] = measure(out, Request("backup", encoded()), ("c", "rust"))
    command = str(out / "probe") + " exact"
    results["exec"] = measure(out, Request("exec", encoded(command=command)), ("c", "rust"))
    return results


def producer_profile(out):
    output = {}
    for entry, body in (("backup", encoded()), ("exec", encoded(command=str(out / "probe") + " exact"))):
        request = Request(entry, body)
        expected = invoke(out, "c", request)[0]
        check(expected[0] == 0 and expected[1].startswith(b"Status: 200 OK"), "producer baseline")
        output[entry] = {}
        for variant in ("c", "rust"):
            samples = []
            for _ in range(3):
                reply, row = invoke(out, variant + "-meter", request, True)
                check(reply == expected, "producer response drift")
                samples.append(row)
            output[entry][variant] = samples
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True, help="pinned cgi-io tar.zst")
    parser.add_argument("--busybox", type=Path, required=True, help="host BusyBox executable")
    parser.add_argument("--second-mount", type=Path, default=Path("/dev/shm"))
    parser.add_argument("--producer-profile", action="store_true", help="separate PID-change memory diagnostic")
    parser.add_argument("--arm-differential", action="store_true", help="offline mixed-ABI compatibility only")
    args = parser.parse_args()
    busybox = args.busybox.resolve()
    with tempfile.TemporaryDirectory(prefix="cgi-io-", dir="/tmp") as work, \
            tempfile.TemporaryDirectory(prefix="cgi-io-", dir=args.second_mount) as other:
        out = Path(work)
        extra = Path(other).resolve() / "target"
        if args.arm_differential:
            check(not args.producer_profile, "use a separate host profile")
            runner = (os.environ["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER"],
                      "-L", os.environ["QEMU_LD_PREFIX"])
            build(out, args.source.resolve(), busybox, extra, metered=False, arm=True)
            for name in ("c", "rust", "reread"):
                check(b"AArch64" in sp.check_output(["readelf", "-h", out / name]), name)
            print(json.dumps({"helpers": "AArch64 QEMU (C -Os, Rust dev); host probe and hashes",
                              "upstream_sha256": SOURCE_SHA, "host_busybox_sha256": sha(busybox),
                              "differential": differential(out, extra, partial(invoke, runner=runner))},
                             indent=2))
            return
        build(out, args.source.resolve(), busybox, extra, producer=args.producer_profile)
        if args.producer_profile:
            print(json.dumps(producer_profile(out), indent=2))
            return
        result = {"machine": platform.machine(), "upstream_sha256": SOURCE_SHA,
                  "host_busybox_sha256": sha(busybox),
                  "differential": differential(out, extra),
                  "producer_is_cgi_process": producer_identity(out),
                  "benchmark": benchmarks(out),
                  "launch_control": launch_control(out)}
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
