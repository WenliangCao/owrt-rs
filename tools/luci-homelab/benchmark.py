#!/usr/bin/env python3
"""Measure two LuCI overlays on one disposable QEMU lab and host.

Results cover regular file bytes, squashfs bytes, QEMU host CPU/memory and
Linux task counters, plus real CGI latency. They do not describe AX3000T CPU,
memory, flash or network performance.
"""

import argparse
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
import time
from types import SimpleNamespace

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import guest


OVERVIEW = "/cgi-bin/luci/admin/status/overview"
DEFAULT_POLL = OVERVIEW + "?poll=1"
ZH_HEADER = "zh-" + "CN,zh;q=0.9"
CLK_TCK = os.sysconf("SC_CLK_TCK")
MEMORY_KEYS = (
    "rss_kib", "hwm_kib", "pss_kib", "pss_anon_kib", "pss_file_kib",
    "private_dirty_kib", "threads",
)
COUNTER_KEYS = (
    "context_switches", "voluntary_context_switches",
    "nonvoluntary_context_switches", "task_wakeup_proxy", "task_wakeups",
    "schedstat_run_ns", "schedstat_wait_ns", "schedstat_timeslices",
)
MKSQUASH_OPTIONS = (
    "-noappend", "-nopad", "-root-owned", "-comp", "xz", "-Xpreset", "9",
    "-Xe", "-Xlc", "0", "-Xlp", "2", "-Xpb", "2", "-b", "256k",
    "-no-xattrs", "-no-progress", "-processors", "1", "-repro-time", "0",
)


def file_sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def latest_overlay(overlays):
    latest = {}
    for overlay in overlays:
        for entry in guest.collect(overlay, False):
            latest[entry[0]] = entry
    return latest


def regular_sizes(root, overlays):
    files = {}
    entries = guest.collect(root, True)
    entries.extend(latest_overlay(overlays).values())
    for rel, path, mode, _link in entries:
        if os.path.isfile(path) and not os.path.islink(path):
            files[rel] = os.stat(path).st_size
        elif not os.path.isdir(path) or os.path.islink(path):
            files.pop(rel, None)
    return files


def size_group(files, predicate):
    values = [size for name, size in files.items() if predicate(name)]
    return {"files": len(values), "bytes": sum(values)}


def raw_inventory(root, overlays):
    files = regular_sizes(root, overlays)
    overlay_files = {}
    for rel, (_, path, mode, link) in latest_overlay(overlays).items():
        if os.path.isfile(path) and not os.path.islink(path):
            overlay_files[rel] = {
                "bytes": os.stat(path).st_size,
                "sha256": file_sha256(Path(path)),
            }
        elif os.path.islink(path):
            overlay_files[rel] = {"symlink": link}
    support = {"usr/lib/rpcd/luci.so", "usr/lib/rpcd/ucode.so"}
    return {
        "categories": {
            "cgi": size_group(files, lambda name: name == "www/cgi-bin/luci"),
            "rust_web": size_group(files, lambda name: name.startswith("www/luci-static/rs/")),
            "luci_static": size_group(files, lambda name: name.startswith("www/luci-static/")),
            "www": size_group(files, lambda name: name.startswith("www/")),
            "ui_support": size_group(
                files,
                lambda name: name.startswith("usr/share/ucode/luci/")
                or name.startswith("usr/lib/lua/luci/i18n/")
                or name in support,
            ),
            "whole_root": size_group(files, lambda _name: True),
        },
        "overlay": {
            "regular_files": sum("bytes" in item for item in overlay_files.values()),
            "regular_bytes": sum(item.get("bytes", 0) for item in overlay_files.values()),
            "files": overlay_files,
        },
    }


def safe_remove(path, work):
    path = path.absolute()
    if not path.is_relative_to(work):
        raise ValueError(f"refusing to remove outside work: {path}")
    if path.is_symlink() or path.is_file():
        path.unlink()
    elif path.exists():
        subprocess.run(
            ["sudo", "rm", "-rf", "--one-file-system", "--", str(path)], check=True
        )


def materialize(root, overlays, destination, work):
    safe_remove(destination, work)
    subprocess.run(["sudo", "cp", "-a", str(root.resolve()), str(destination)], check=True)
    for overlay in overlays:
        subprocess.run(
            ["sudo", "cp", "-a", f"{overlay.resolve()}/.", f"{destination}/"], check=True
        )
    subprocess.run(
        ["sudo", "chown", "-R", f"{os.getuid()}:{os.getgid()}", str(destination)],
        check=True,
    )


def compressed_inventory(root, overlays, tool, label, work):
    folder = work / "squashfs"
    folder.mkdir(parents=True, exist_ok=True)
    tree = folder / f"{label}-root"
    output = folder / f"{label}.sqfs"
    safe_remove(output, work)
    materialize(root, overlays, tree, work)
    try:
        started = time.monotonic()
        completed = subprocess.run(
            [tool, str(tree), str(output), *MKSQUASH_OPTIONS],
            cwd=work,
            capture_output=True,
            text=True,
        )
        if completed.returncode != 0:
            raise RuntimeError(f"mksquashfs failed: {completed.stderr}")
        return {
            "path": str(output),
            "bytes": output.stat().st_size,
            "sha256": file_sha256(output),
            "seconds": round(time.monotonic() - started, 4),
            "options": "xz preset 9 with 256k blocks and normalized timestamps",
        }
    finally:
        safe_remove(tree, work)


def task_counters(pid):
    voluntary = nonvoluntary = tasks = wait_ns = run_ns = slices = 0
    wakeups = None
    for task in Path(f"/proc/{pid}/task").iterdir():
        try:
            status = (task / "status").read_text()
            sched = (task / "sched").read_text()
            schedstat = (task / "schedstat").read_text().split()
        except FileNotFoundError:
            continue
        for line in status.splitlines():
            if line.startswith("voluntary_ctxt_switches:"):
                voluntary += int(line.split()[1])
            elif line.startswith("nonvoluntary_ctxt_switches:"):
                nonvoluntary += int(line.split()[1])
        fields = {
            match.group(1): int(match.group(2))
            for match in re.finditer(r"^([A-Za-z0-9_.]+)\s*:\s*(\d+)\s*$", sched, re.M)
        }
        if "nr_wakeups" in fields:
            wakeups = (wakeups or 0) + fields["nr_wakeups"]
        if len(schedstat) >= 3:
            run_ns += int(schedstat[0])
            wait_ns += int(schedstat[1])
            slices += int(schedstat[2])
        tasks += 1
    return {
        "qemu_tasks": tasks,
        "context_switches": voluntary + nonvoluntary,
        "voluntary_context_switches": voluntary,
        "nonvoluntary_context_switches": nonvoluntary,
        "task_wakeup_proxy": voluntary,
        "task_wakeups": wakeups,
        "schedstat_run_ns": run_ns,
        "schedstat_wait_ns": wait_ns,
        "schedstat_timeslices": slices,
    }


def parse_kib_fields(text):
    result = {}
    for line in text.splitlines():
        if ":" in line:
            name, value = line.split(":", 1)
            parts = value.strip().split()
            if parts and parts[0].isdigit():
                result[name] = int(parts[0])
    return result


def proc_snapshot(pid):
    tail = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    status = parse_kib_fields(Path(f"/proc/{pid}/status").read_text())
    try:
        rollup = parse_kib_fields(Path(f"/proc/{pid}/smaps_rollup").read_text())
    except FileNotFoundError:
        rollup = {}
    snapshot = {
        "cpu_seconds": (int(tail[11]) + int(tail[12])) / CLK_TCK,
        "rss_kib": status.get("VmRSS", 0),
        "hwm_kib": status.get("VmHWM", 0),
        "threads": status.get("Threads", 0),
        "pss_kib": rollup.get("Pss", 0),
        "pss_anon_kib": rollup.get("Pss_Anon", 0),
        "pss_file_kib": rollup.get("Pss_File", 0),
        "private_dirty_kib": rollup.get("Private_Dirty", 0),
    }
    snapshot.update(task_counters(pid))
    return snapshot


def host_cpu_times():
    values = [int(item) for item in Path("/proc/stat").read_text().splitlines()[0].split()[1:]]
    return sum(values), values[3] + (values[4] if len(values) > 4 else 0)


def host_busy(before, after):
    total, idle = after[0] - before[0], after[1] - before[1]
    return round(100 * (1 - idle / total), 2) if total > 0 else None


def memory_summary(samples):
    result = {}
    for name in MEMORY_KEYS:
        values = [sample[name] for sample in samples]
        result[name] = {
            "start": values[0], "end": values[-1], "min": min(values), "max": max(values)
        }
    return result


def window_metrics(before, after, elapsed, host_before, host_after, samples):
    cpu = after["cpu_seconds"] - before["cpu_seconds"]
    scheduler = {
        name: None if before[name] is None or after[name] is None else after[name] - before[name]
        for name in COUNTER_KEYS
    }
    return {
        "wall_seconds": round(elapsed, 4),
        "qemu_cpu_seconds": round(cpu, 4),
        "qemu_cpu_percent": round(100 * cpu / elapsed, 2),
        "host_busy_percent": host_busy(host_before, host_after),
        "memory": memory_summary(samples + [after]),
        "scheduler": scheduler,
    }


def timed_window(pid, seconds, sample_seconds=0.5):
    before, host_before = proc_snapshot(pid), host_cpu_times()
    started, samples = time.monotonic(), [before]
    while True:
        remaining = seconds - (time.monotonic() - started)
        if remaining <= 0:
            break
        time.sleep(min(sample_seconds, remaining))
        samples.append(proc_snapshot(pid))
    after, host_after = proc_snapshot(pid), host_cpu_times()
    return window_metrics(
        before, after, time.monotonic() - started, host_before, host_after, samples
    )


def request(port, method, path, body=None, cookie=None):
    headers = {"Accept-Language": ZH_HEADER}
    if body is not None:
        headers["Content-Type"] = "application/x-www-form-urlencoded"
        headers["Content-Length"] = str(len(body))
    if cookie:
        headers["Cookie"] = cookie
    started = time.monotonic_ns()
    status, response_headers, response_body = guest.http_request(
        port, method, path, body, headers
    )
    return status, response_headers, response_body, (time.monotonic_ns() - started) / 1e6


def login(port):
    status, headers, _body, latency = request(
        port, "POST", "/cgi-bin/luci/", "luci_username=root&luci_password="
    )
    cookies = [
        value.split(";", 1)[0]
        for name, value in headers
        if name.lower() == "set-cookie"
    ]
    if status != 302 or not cookies:
        raise RuntimeError(f"synthetic login failed: status={status}, cookies={len(cookies)}")
    return "; ".join(cookies), latency


def contains_cjk(text):
    return any("\u4e00" <= char <= "\u9fff" for char in text)


def page(port, cookie, path):
    status, _headers, body, latency = request(port, "GET", path, cookie=cookie)
    if status != 200 or not body:
        raise RuntimeError(f"CGI failed: path={path}, status={status}, bytes={len(body)}")
    text = body.decode("utf-8", "replace")
    return {
        "status": status,
        "bytes": len(body),
        "latency_ms": round(latency, 4),
        "contains_html": "<html" in text.lower() or "<!doctype" in text.lower(),
        "contains_cjk": contains_cjk(text),
    }


def latency_summary(values):
    return {
        "count": len(values),
        "median_ms": round(statistics.median(values), 4),
        "max_ms": round(max(values), 4),
        "all_ms": [round(value, 4) for value in values],
    }


def poll_workload(pid, port, cookie, path, count, interval):
    before, host_before = proc_snapshot(pid), host_cpu_times()
    started, samples, requests = time.monotonic(), [before], []
    for index in range(count):
        remaining = started + index * interval - time.monotonic()
        if remaining > 0:
            time.sleep(remaining)
        status, _headers, body, latency = request(port, "GET", path, cookie=cookie)
        if status != 200 or not body:
            raise RuntimeError(f"poll failed: path={path}, status={status}, bytes={len(body)}")
        requests.append(
            {
                "index": index,
                "scheduled_ms": round(index * interval * 1000, 1),
                "actual_ms": round((time.monotonic() - started) * 1000, 1),
                "latency_ms": round(latency, 4),
                "status": status,
                "bytes": len(body),
                "contains_cjk": contains_cjk(body.decode("utf-8", "replace")),
            }
        )
        samples.append(proc_snapshot(pid))
    remaining = started + count * interval - time.monotonic()
    if remaining > 0:
        time.sleep(remaining)
    after, host_after = proc_snapshot(pid), host_cpu_times()
    result = window_metrics(
        before, after, time.monotonic() - started, host_before, host_after, samples
    )
    result.update(
        {
            "path": path,
            "count": count,
            "interval_seconds": interval,
            "requests": requests,
            "latency": latency_summary([item["latency_ms"] for item in requests]),
        }
    )
    return result


def residency_workload(
    pid, port, cookie, path, seconds, sample_seconds, mode, poll_interval
):
    if seconds <= 0:
        return None
    before, host_before = proc_snapshot(pid), host_cpu_times()
    started, samples, trend, requests = time.monotonic(), [before], [], []
    next_sample = started + sample_seconds
    next_poll = started if mode == "poll" else None
    while True:
        now, end = time.monotonic(), started + seconds
        if now >= end:
            break
        targets = [next_sample, end]
        if next_poll is not None:
            targets.append(next_poll)
        target = min(targets)
        if target > now:
            time.sleep(target - now)
        now = time.monotonic()
        if now >= next_sample:
            sample = proc_snapshot(pid)
            samples.append(sample)
            trend.append(
                {
                    "elapsed_s": round(now - started, 3),
                    **{name: sample[name] for name in (
                        "cpu_seconds", "rss_kib", "pss_kib", "hwm_kib", "threads",
                        "context_switches", "voluntary_context_switches",
                        "task_wakeup_proxy", "task_wakeups", "schedstat_wait_ns",
                    )},
                    "host_busy_percent": host_busy(host_before, host_cpu_times()),
                }
            )
            next_sample += sample_seconds
            while next_sample <= now:
                next_sample += sample_seconds
        if next_poll is not None and now >= next_poll and now < end:
            status, _headers, body, latency = request(port, "GET", path, cookie=cookie)
            if status != 200 or not body:
                raise RuntimeError(f"residency poll failed: status={status}, bytes={len(body)}")
            requests.append(
                {
                    "elapsed_s": round(time.monotonic() - started, 3),
                    "latency_ms": round(latency, 4),
                    "status": status,
                    "bytes": len(body),
                    "contains_cjk": contains_cjk(body.decode("utf-8", "replace")),
                }
            )
            next_poll += poll_interval
    after, host_after = proc_snapshot(pid), host_cpu_times()
    result = window_metrics(
        before, after, time.monotonic() - started, host_before, host_after, samples
    )
    result.update(
        {
            "sample_interval_seconds": sample_seconds,
            "rss_growth_kib": after["rss_kib"] - before["rss_kib"],
            "pss_growth_kib": after["pss_kib"] - before["pss_kib"],
            "mode": mode,
            "poll_interval_seconds": poll_interval if mode == "poll" else None,
            "poll_count": len(requests),
            "requests": requests,
            "poll_latency": (
                latency_summary([item["latency_ms"] for item in requests])
                if requests else None
            ),
            "trend": trend,
        }
    )
    return result


def start_guest(args, overlays):
    with contextlib.redirect_stdout(io.StringIO()):
        guest.run(
            SimpleNamespace(
                work=args.work,
                fixtures=args.fixtures,
                overlay=overlays,
                log_source="none",
                port=args.port,
                timeout=args.timeout,
            )
        )
    return int(json.loads((args.work / "current.json").read_text())["pid"])


def measure_arm(label, args, root, overlays, poll_path):
    print(f"[{label}] boot QEMU", file=sys.stderr, flush=True)
    pid = start_guest(args, overlays)
    try:
        time.sleep(args.settle_seconds)
        print(f"[{label}] idle {args.idle_seconds}s", file=sys.stderr, flush=True)
        idle = timed_window(pid, args.idle_seconds)
        cookie, login_ms = login(args.port)
        print(f"[{label}] initial overview", file=sys.stderr, flush=True)
        initial = page(args.port, cookie, OVERVIEW)
        print(
            f"[{label}] {args.poll_count} real CGI polls at {args.poll_interval}s cadence",
            file=sys.stderr,
            flush=True,
        )
        polling = poll_workload(
            pid, args.port, cookie, poll_path, args.poll_count, args.poll_interval
        )
        residency = residency_workload(
            pid,
            args.port,
            cookie,
            poll_path,
            args.residency_seconds,
            args.residency_sample_seconds,
            args.residency_mode,
            args.residency_poll_interval,
        )
        if residency:
            print(
                f"[{label}] residency {args.residency_seconds}s mode={args.residency_mode}",
                file=sys.stderr,
                flush=True,
            )
        return {
            "label": label,
            "pid": pid,
            "overlays": [str(path) for path in overlays],
            "raw": raw_inventory(root, overlays),
            "idle": idle,
            "login": {"latency_ms": round(login_ms, 4), "status": 302},
            "initial_overview": initial,
            "polling": polling,
            "residency": residency,
        }
    finally:
        with contextlib.redirect_stdout(io.StringIO()):
            guest.stop(args.work)


def nested(value, path):
    for key in path:
        if not isinstance(value, dict):
            return None
        value = value.get(key)
    return value


def percent_change(first, second):
    if first is None or second is None or first == 0:
        return None
    return round((second / first - 1) * 100, 4)


def comparison(baseline, candidate):
    pairs = (
        ("overlay_bytes_percent", ("raw", "overlay", "regular_bytes")),
        ("squashfs_bytes_percent", ("squashfs", "bytes")),
        ("idle_qemu_cpu_seconds_percent", ("idle", "qemu_cpu_seconds")),
        ("poll_qemu_cpu_seconds_percent", ("polling", "qemu_cpu_seconds")),
        ("idle_rss_max_kib_percent", ("idle", "memory", "rss_kib", "max")),
        ("poll_rss_max_kib_percent", ("polling", "memory", "rss_kib", "max")),
        ("initial_overview_ms_percent", ("initial_overview", "latency_ms")),
        ("poll_median_ms_percent", ("polling", "latency", "median_ms")),
        ("poll_voluntary_ctxt_switches_percent", ("polling", "scheduler", "voluntary_context_switches")),
        ("poll_schedstat_wait_ns_percent", ("polling", "scheduler", "schedstat_wait_ns")),
        ("residency_qemu_cpu_seconds_percent", ("residency", "qemu_cpu_seconds")),
        ("residency_rss_growth_kib_percent", ("residency", "rss_growth_kib")),
        ("residency_end_rss_kib_percent", ("residency", "memory", "rss_kib", "end")),
        ("residency_poll_median_ms_percent", ("residency", "poll_latency", "median_ms")),
        ("residency_voluntary_ctxt_switches_percent", ("residency", "scheduler", "voluntary_context_switches")),
    )
    result = {
        "raw_bytes_percent": {
            name: percent_change(
                baseline["raw"]["categories"][name]["bytes"],
                candidate["raw"]["categories"][name]["bytes"],
            )
            for name in baseline["raw"]["categories"]
        }
    }
    for name, path in pairs:
        result[name] = percent_change(nested(baseline, path), nested(candidate, path))
    return result


def command_version(command):
    try:
        return subprocess.check_output(command, text=True, stderr=subprocess.STDOUT).splitlines()[0]
    except (OSError, subprocess.CalledProcessError):
        return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--fixtures", type=Path, required=True)
    parser.add_argument("--baseline-overlay", type=Path, action="append", default=[])
    parser.add_argument("--candidate-overlay", type=Path, action="append", default=[])
    parser.add_argument("--port", type=int, default=18086)
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--settle-seconds", type=float, default=3.0)
    parser.add_argument("--idle-seconds", type=float, default=8.0)
    parser.add_argument("--poll-count", type=int, default=6)
    parser.add_argument("--poll-interval", type=float, default=5.0)
    parser.add_argument("--residency-seconds", type=float, default=0.0)
    parser.add_argument("--residency-sample-seconds", type=float, default=5.0)
    parser.add_argument("--residency-mode", choices=("idle", "poll"), default="idle")
    parser.add_argument("--residency-poll-interval", type=float, default=5.0)
    parser.add_argument("--order", choices=("baseline-first", "candidate-first"), default="baseline-first")
    parser.add_argument("--baseline-poll-path", default=DEFAULT_POLL)
    parser.add_argument("--candidate-poll-path", default=DEFAULT_POLL)
    parser.add_argument("--mksquashfs")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--case", default="baseline-aa")
    args = parser.parse_args()

    args.work = args.work.resolve()
    args.fixtures = args.fixtures.resolve()
    root = args.work / "rom-v041"
    if not root.is_dir():
        raise SystemExit(f"missing root symlink or directory: {root}")
    arms = {
        "baseline": (args.baseline_overlay, args.baseline_poll_path),
        "candidate": (args.candidate_overlay, args.candidate_poll_path),
    }
    for overlays, _path in arms.values():
        if any(not path.resolve().is_dir() for path in overlays):
            raise SystemExit("missing overlay directory")
    if args.poll_count < 2 or args.poll_interval <= 0 or args.idle_seconds <= 0:
        raise SystemExit("poll-count must be >= 2 and intervals must be positive")
    if args.residency_seconds < 0 or (
        args.residency_seconds > 0 and args.residency_sample_seconds <= 0
    ):
        raise SystemExit("residency duration must be non-negative and sample interval positive")
    if args.residency_seconds > 0 and args.residency_mode == "poll" and args.residency_poll_interval <= 0:
        raise SystemExit("residency poll interval must be positive")
    mksquashfs = args.mksquashfs or shutil.which("mksquashfs4")
    if not mksquashfs:
        raise SystemExit("pass --mksquashfs for the native mksquashfs4 executable")
    output = args.output.resolve()
    if not output.is_relative_to(args.work):
        raise SystemExit(f"output must be inside the isolated work directory: {args.work}")
    output.parent.mkdir(parents=True, exist_ok=True)

    measured = {}
    order = ("baseline", "candidate")
    if args.order == "candidate-first":
        order = tuple(reversed(order))
    for label in order:
        overlay_paths, poll_path = arms[label]
        overlays = [path.resolve() for path in overlay_paths]
        print(f"compressing {label} rootfs", file=sys.stderr, flush=True)
        compressed = compressed_inventory(root, overlays, mksquashfs, label, args.work)
        arm = measure_arm(label, args, root, overlays, poll_path)
        arm["squashfs"] = compressed
        measured[label] = arm

    uname = os.uname()
    report = {
        "schema": 3,
        "case": args.case,
        "scope": "isolated QEMU TCG guest and host QEMU process; not AX3000T hardware",
        "workload": {
            "login": "synthetic root empty password in RAM guest",
            "language": "zh-cn",
            "initial_path": OVERVIEW,
            "baseline_poll_path": args.baseline_poll_path,
            "candidate_poll_path": args.candidate_poll_path,
            "poll_count": args.poll_count,
            "poll_interval_seconds": args.poll_interval,
            "idle_seconds": args.idle_seconds,
            "residency_seconds": args.residency_seconds,
            "residency_sample_seconds": args.residency_sample_seconds,
            "residency_mode": args.residency_mode,
            "residency_poll_interval_seconds": (
                args.residency_poll_interval if args.residency_mode == "poll" else None
            ),
            "arm_order": list(order),
            "settle_seconds": args.settle_seconds,
            "request_connections": "one new HTTP connection per request",
            "qemu_memory_mib": 256,
            "qemu_cpus": 2,
            "qemu_accel": "tcg,tb-size=16",
            "squashfs_options": "xz preset 9, 256k blocks, normalized timestamps",
        },
        "environment": {
            "uname": {
                "sysname": uname.sysname,
                "release": uname.release,
                "machine": uname.machine,
            },
            "cpu_count": os.cpu_count(),
            "loadavg_end": list(os.getloadavg()),
            "qemu": command_version(["qemu-system-aarch64", "--version"]),
            "mksquashfs": command_version([mksquashfs, "-version"]),
            "qemu_tcg_note": "QEMU host CPU time is translated work, not guest cycles or router CPU percent",
            "memory_note": "RSS and PSS belong to QEMU on the host and include fixed guest allocation and TCG runtime",
            "scheduler_note": "Linux /proc counters cover QEMU host threads only; task_wakeup_proxy is voluntary context switches and task_wakeups is null when nr_wakeups is unavailable",
            "privacy_note": "results omit cookies, request bodies, credentials and guest console logs",
        },
        "baseline": measured["baseline"],
        "candidate": measured["candidate"],
        "comparison": comparison(measured["baseline"], measured["candidate"]),
    }
    output.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n")
    print(f"output={output}")
    print(json.dumps(report["comparison"], ensure_ascii=False, sort_keys=True))


if __name__ == "__main__":
    main()
