#!/usr/bin/env python3
"""Reproducible base-vs-head head-to-head performance runner.

Builds two Git revisions (or reuses pre-extracted trees) with the pinned
huacnlee/cargo toolchain and compares them across interleaved runs (>=5 by
default), reporting median and min..max spread for:

  1. End-to-end loopback stack (`ubusd-rs` + `rpcd-rs` + `httpd-rs`):
     - `static_27B_keepalive`
     - `static_4KB_keepalive`
     - `ubus_1call_noauth`
     - `ubus_20call_batch_noauth`
     - `ubus_1call_auth`
     - `ubus_20call_batch_auth`
     plus steady-state `/proc/<pid>/status` VmRSS and VmHWM (KiB).
  2. End-to-end loopback UDP DNS (`dnsmasq-rs`):
     - `dns_local_a_udp` plus steady-state VmRSS and VmHWM (KiB).
  3. Committed component micro-profilers (`--suite all` or `--suite profilers`):
     `host_paths`, `cache_paths`, `httpd/profile`, `netifd/profile`,
     `procd/profile`, `ubusd/profile`, `rpcd/session_acl_profile`,
     `rpcd/luci_profile`.

Laboratory host measurements only; not a substitute for AX3000T device runs.
"""
import argparse
import getpass
import http.client
import json
import os
from pathlib import Path
import shutil
import socket
import statistics
import struct
import subprocess
import sys
import tempfile
import time


REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_SID = "00000000000000000000000000000000"

E2E_CASES = (
    "static_27B_keepalive",
    "static_4KB_keepalive",
    "ubus_1call_noauth",
    "ubus_20call_batch_noauth",
    "ubus_1call_auth",
    "ubus_20call_batch_auth",
)

PROFILERS = (
    ("dnsmasq_cache_paths", "components/dnsmasq/Cargo.toml", "cache_paths", []),
    ("host_paths", "tools/benchmark/Cargo.toml", "host_paths", []),
    ("httpd_profile", "components/httpd/Cargo.toml", "profile", ["5000"]),
    ("netifd_profile", "components/netifd/Cargo.toml", "profile", []),
    ("procd_profile", "components/procd/Cargo.toml", "profile", []),
    ("ubusd_profile", "components/ubusd/Cargo.toml", "profile", []),
    ("rpcd_session_acl", "components/rpcd/Cargo.toml", "session_acl_profile", []),
    ("rpcd_luci", "components/rpcd/Cargo.toml", "luci_profile", []),
)


def summarize(samples):
    """Return median, min, max, spread (max-min), and IQR for numeric samples."""
    if not samples:
        raise ValueError("cannot summarize empty sample list")
    ordered = sorted(float(x) for x in samples)
    med = statistics.median(ordered)
    lo, hi = ordered[0], ordered[-1]
    n = len(ordered)
    if n >= 4:
        qs = statistics.quantiles(ordered, n=4)
        iqr = qs[2] - qs[0]
    else:
        iqr = hi - lo
    return {
        "n": n,
        "median": med,
        "min": lo,
        "max": hi,
        "spread": hi - lo,
        "iqr": iqr,
        "samples": [float(x) for x in samples],
    }


def parse_proc_status_rss(text):
    """Parse VmRSS and VmHWM (KiB) from Linux /proc/<pid>/status text."""
    out = {}
    for line in text.splitlines():
        if line.startswith("VmRSS:") or line.startswith("VmHWM:"):
            key, rest = line.split(":", 1)
            fields = rest.strip().split()
            if fields:
                out[key] = int(fields[0])
    return out


def read_proc_rss(pid):
    """Read VmRSS and VmHWM (KiB) for a running Linux process."""
    path = Path(f"/proc/{pid}/status")
    if not path.is_file():
        return {}
    return parse_proc_status_rss(path.read_text(errors="replace"))


def parse_profiler_output(text):
    """Parse either 4-column whitespace or CSV profiler stdout into {stage: ns_per_op}."""
    results = {}
    lines = [line.strip() for line in text.splitlines() if line.strip()]
    if not lines:
        return results
    if lines[0].startswith("stage,"):
        header = lines[0].split(",")
        ns_idx = header.index("ns_per_op")
        for line in lines[1:]:
            parts = line.split(",")
            if len(parts) > ns_idx:
                try:
                    results[parts[0]] = float(parts[ns_idx])
                except ValueError:
                    continue
        return results
    for line in lines:
        parts = line.split()
        if len(parts) == 4:
            try:
                int(parts[1])
                results[parts[0]] = float(parts[3])
            except ValueError:
                continue
    return results


def build_dns_a_query(txid, name):
    """Build a minimal uncompressed DNS IN A query packet."""
    labels = b"".join(bytes([len(p)]) + p.encode("ascii") for p in name.rstrip(".").split("."))
    header = struct.pack("!HHHHHH", txid & 0xFFFF, 0x0100, 1, 0, 0, 0)
    question = labels + b"\x00" + struct.pack("!HH", 1, 1)
    return header + question


def dns_reply_matches_a(reply, txid, expected_ipv4):
    """Verify a DNS reply has matching txid, QR=1, RCODE=0, ANCOUNT>=1, and expected IPv4."""
    if len(reply) < 16:
        return False
    r_txid, flags, _qd, an, _ns, _ar = struct.unpack("!HHHHHH", reply[:12])
    if r_txid != (txid & 0xFFFF):
        return False
    if (flags & 0x800F) != 0x8000 or an < 1:
        return False
    return socket.inet_aton(expected_ipv4) == reply[-4:]


def check_cargo_toolchain():
    """Enforce the repository huacnlee/cargo invariant before running Cargo."""
    out = subprocess.check_output(["cargo", "-V"], text=True).strip()
    if "huacnlee/cargo" not in out:
        raise SystemExit(f"refusing to build: cargo -V is not huacnlee/cargo: {out}")
    return out


def free_tcp_port():
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def free_udp_port():
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def extract_revision(repo, rev, dst):
    """Extract a clean Git tree into dst using `git archive`."""
    dst.mkdir(parents=True, exist_ok=True)
    archive = subprocess.Popen(
        ["git", "-C", str(repo), "archive", rev],
        stdout=subprocess.PIPE,
    )
    try:
        untar = subprocess.run(["tar", "-x", "-C", str(dst)], stdin=archive.stdout, check=True)
        archive.stdout.close()
        rc = archive.wait()
        if rc != 0 or untar.returncode != 0:
            raise RuntimeError(f"git archive failed for {rev}")
    finally:
        if archive.poll() is None:
            archive.kill()
            archive.wait()


def build_bins(src_dir, suites):
    """Build native release binaries required by selected suites without overriding target-dir."""
    manifests = []
    if "e2e" in suites:
        manifests.extend([
            ("components/ubusd/Cargo.toml", "ubusd-rs"),
            ("components/rpcd/Cargo.toml", "rpcd-rs"),
            ("components/httpd/Cargo.toml", "httpd-rs"),
        ])
    if "dns" in suites:
        manifests.append(("components/dnsmasq/Cargo.toml", "dnsmasq-rs"))
    bins = {}
    for manifest, name in manifests:
        mpath = src_dir / manifest
        subprocess.run(
            ["cargo", "build", "--release", "--locked", "--bin", name, "--manifest-path", str(mpath)],
            cwd=str(src_dir),
            check=True,
        )
        exe = mpath.parent / "target" / "release" / name
        if not exe.is_file():
            raise FileNotFoundError(f"expected built binary at {exe}")
        bins[name] = exe
    if "profilers" in suites:
        for _label, manifest, example, _args in PROFILERS:
            mpath = src_dir / manifest
            subprocess.run(
                ["cargo", "build", "--release", "--locked", "--example", example, "--manifest-path", str(mpath)],
                cwd=str(src_dir),
                check=True,
            )
    return bins


def wait_for_file(path, timeout=5.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if path.exists():
            return
        time.sleep(0.02)
    raise TimeoutError(f"timed out waiting for {path}")


def wait_for_tcp(port, timeout=5.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                return
        except OSError:
            time.sleep(0.02)
    raise TimeoutError(f"timed out waiting for 127.0.0.1:{port}")


def post_ubus(conn, body_bytes):
    conn.request(
        "POST",
        "/ubus",
        body=body_bytes,
        headers={"Content-Type": "application/json", "Connection": "keep-alive"},
    )
    resp = conn.getresponse()
    data = resp.read()
    if resp.status != 200:
        raise RuntimeError(f"/ubus HTTP {resp.status}: {data[:200]!r}")
    return data


def get_static(conn, path, expected_len):
    conn.request("GET", path, headers={"Connection": "keep-alive"})
    resp = conn.getresponse()
    data = resp.read()
    if resp.status != 200 or len(data) != expected_len:
        raise RuntimeError(f"GET {path} status={resp.status} len={len(data)} != {expected_len}")


def terminate_procs(procs):
    for p in reversed(procs):
        if p.poll() is None:
            p.terminate()
    deadline = time.monotonic() + 3.0
    for p in reversed(procs):
        rem = max(0.05, deadline - time.monotonic())
        try:
            p.wait(timeout=rem)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()


def setup_ubusd_acl(acl_dir):
    """Install a temporary root-owned ACL for non-root ubusd runs if needed."""
    acl_dir.mkdir(parents=True, exist_ok=True)
    if os.geteuid() == 0:
        return None
    user = getpass.getuser()
    acl_doc = json.dumps({
        "user": user,
        "publish": ["*"],
        "subscribe": ["*"],
        "listen": ["*"],
        "send": ["*"],
        "access": {"*": {"methods": ["*"]}},
    })
    staged = acl_dir / "bench.json.tmp"
    staged.write_text(acl_doc + "\n")
    target = acl_dir / "bench.json"
    res = subprocess.run(
        ["sudo", "-n", "install", "-o", "0", "-g", "0", "-m", "644", str(staged), str(target)],
        capture_output=True,
        text=True,
    )
    staged.unlink(missing_ok=True)
    if res.returncode != 0:
        raise RuntimeError(
            "non-root ubusd requires either running as root or passwordless sudo "
            f"to install a temporary root-owned ACL file: {res.stderr.strip()}"
        )
    return target


def cleanup_ubusd_acl(target):
    if target is not None and target.exists():
        subprocess.run(["sudo", "-n", "rm", "-f", str(target)], check=False)


def run_e2e_once(bins, requests_n, batch_requests_n, warmup):
    """Run one complete ubusd-rs + rpcd-rs + httpd-rs loopback benchmark and capture RSS."""
    tmp = Path(tempfile.mkdtemp(prefix="owrt-h2h-e2e-"))
    acl_file = None
    procs = []
    try:
        acl_dir = tmp / "acl"
        acl_file = setup_ubusd_acl(acl_dir)
        docroot = tmp / "www"
        docroot.mkdir()
        (docroot / "hello.txt").write_bytes(b"hello openwrt rust httpd!!\n")
        (docroot / "page.html").write_bytes(b"A" * 4096)

        sock = tmp / "ubus.sock"
        p_noauth = free_tcp_port()
        p_auth = free_tcp_port()

        ubusd_log = (tmp / "ubusd.log").open("wb")
        rpcd_log = (tmp / "rpcd.log").open("wb")
        httpd_noauth_log = (tmp / "httpd-noauth.log").open("wb")
        httpd_auth_log = (tmp / "httpd-auth.log").open("wb")

        p_ubusd = subprocess.Popen(
            [str(bins["ubusd-rs"]), "-s", str(sock), "-A", str(acl_dir)],
            stdout=ubusd_log,
            stderr=subprocess.STDOUT,
        )
        procs.append(p_ubusd)
        wait_for_file(sock)

        p_rpcd = subprocess.Popen(
            [str(bins["rpcd-rs"]), "-s", str(sock)],
            stdout=rpcd_log,
            stderr=subprocess.STDOUT,
        )
        procs.append(p_rpcd)

        p_httpd_noauth = subprocess.Popen(
            [
                str(bins["httpd-rs"]), "-f",
                "-h", str(docroot),
                "-p", f"127.0.0.1:{p_noauth}",
                "-u", "/ubus", "-U", str(sock),
                "-a", "-k", "30",
            ],
            stdout=httpd_noauth_log,
            stderr=subprocess.STDOUT,
        )
        procs.append(p_httpd_noauth)

        p_httpd_auth = subprocess.Popen(
            [
                str(bins["httpd-rs"]), "-f",
                "-h", str(docroot),
                "-p", f"127.0.0.1:{p_auth}",
                "-u", "/ubus", "-U", str(sock),
                "-k", "30",
            ],
            stdout=httpd_auth_log,
            stderr=subprocess.STDOUT,
        )
        procs.append(p_httpd_auth)

        wait_for_tcp(p_noauth)
        wait_for_tcp(p_auth)

        # Wait until rpcd has registered `session` and `luci` on ubusd.
        probe = json.dumps({
            "jsonrpc": "2.0", "id": 1, "method": "call",
            "params": [DEFAULT_SID, "luci", "getUnixtime", {}],
        }).encode()
        deadline = time.monotonic() + 5.0
        ready = False
        while time.monotonic() < deadline:
            c = http.client.HTTPConnection("127.0.0.1", p_noauth, timeout=2)
            try:
                raw = post_ubus(c, probe)
                parsed = json.loads(raw)
                if isinstance(parsed.get("result"), list) and parsed["result"][0] == 0:
                    ready = True
                    break
            except Exception:
                pass
            finally:
                c.close()
            time.sleep(0.05)
        if not ready:
            raise RuntimeError(
                "rpcd failed to become ready on /ubus; logs:\n"
                + (tmp / "ubusd.log").read_text(errors="replace")
                + "\n"
                + (tmp / "rpcd.log").read_text(errors="replace")
            )

        # Create an authenticated session and grant luci.getUnixtime.
        c_setup = http.client.HTTPConnection("127.0.0.1", p_noauth, timeout=5)
        try:
            create_req = json.dumps({
                "jsonrpc": "2.0", "id": 10, "method": "call",
                "params": [DEFAULT_SID, "session", "create", {"timeout": 300}],
            }).encode()
            create_res = json.loads(post_ubus(c_setup, create_req))
            sid = create_res["result"][1]["ubus_rpc_session"]

            grant_req = json.dumps({
                "jsonrpc": "2.0", "id": 11, "method": "call",
                "params": [
                    sid, "session", "grant",
                    {
                        "scope": "ubus",
                        "objects": [["luci", "getUnixtime"]],
                    },
                ],
            }).encode()
            grant_res = json.loads(post_ubus(c_setup, grant_req))
            if grant_res.get("result") != [0]:
                raise RuntimeError(f"session.grant failed: {grant_res}")
        finally:
            c_setup.close()

        # Positive control: unauthenticated call on auth port must be denied (-32002).
        c_check = http.client.HTTPConnection("127.0.0.1", p_auth, timeout=5)
        try:
            denied = json.loads(post_ubus(c_check, probe))
            if denied.get("error", {}).get("code") != -32002:
                raise RuntimeError(f"expected auth denial -32002 on auth port, got {denied}")
            allowed_req = json.dumps({
                "jsonrpc": "2.0", "id": 12, "method": "call",
                "params": [sid, "luci", "getUnixtime", {}],
            }).encode()
            allowed = json.loads(post_ubus(c_check, allowed_req))
            if not (isinstance(allowed.get("result"), list) and allowed["result"][0] == 0):
                raise RuntimeError(f"expected auth allow [0, ...], got {allowed}")
        finally:
            c_check.close()

        noauth_1 = probe
        noauth_20 = json.dumps([
            {
                "jsonrpc": "2.0", "id": i + 1, "method": "call",
                "params": [DEFAULT_SID, "luci", "getUnixtime", {}],
            }
            for i in range(20)
        ]).encode()
        auth_1 = json.dumps({
            "jsonrpc": "2.0", "id": 1, "method": "call",
            "params": [sid, "luci", "getUnixtime", {}],
        }).encode()
        auth_20 = json.dumps([
            {
                "jsonrpc": "2.0", "id": i + 1, "method": "call",
                "params": [sid, "luci", "getUnixtime", {}],
            }
            for i in range(20)
        ]).encode()

        metrics = {}

        def time_static(case_name, path, expected_len):
            c = http.client.HTTPConnection("127.0.0.1", p_noauth, timeout=10)
            try:
                for _ in range(warmup):
                    get_static(c, path, expected_len)
                t0 = time.perf_counter_ns()
                for _ in range(requests_n):
                    get_static(c, path, expected_len)
                dt = time.perf_counter_ns() - t0
                metrics[case_name] = (dt / requests_n) / 1000.0
            finally:
                c.close()

        def time_ubus(case_name, port, body, count, expected_items):
            c = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
            try:
                for _ in range(min(warmup, count)):
                    raw = post_ubus(c, body)
                    parsed = json.loads(raw)
                    if expected_items == 1:
                        if parsed["result"][0] != 0:
                            raise RuntimeError(f"{case_name} failed: {parsed}")
                    else:
                        if len(parsed) != expected_items or parsed[-1]["result"][0] != 0:
                            raise RuntimeError(f"{case_name} batch failed")
                t0 = time.perf_counter_ns()
                for _ in range(count):
                    post_ubus(c, body)
                dt = time.perf_counter_ns() - t0
                metrics[case_name] = (dt / count) / 1000.0
            finally:
                c.close()

        time_static("static_27B_keepalive", "/hello.txt", 27)
        time_static("static_4KB_keepalive", "/page.html", 4096)
        time_ubus("ubus_1call_noauth", p_noauth, noauth_1, requests_n, 1)
        time_ubus("ubus_20call_batch_noauth", p_noauth, noauth_20, batch_requests_n, 20)
        time_ubus("ubus_1call_auth", p_auth, auth_1, requests_n, 1)
        time_ubus("ubus_20call_batch_auth", p_auth, auth_20, batch_requests_n, 20)

        rss = {
            "ubusd-rs": read_proc_rss(p_ubusd.pid),
            "rpcd-rs": read_proc_rss(p_rpcd.pid),
            "httpd-rs": read_proc_rss(p_httpd_auth.pid),
        }
        return metrics, rss
    finally:
        terminate_procs(procs)
        cleanup_ubusd_acl(acl_file)
        shutil.rmtree(tmp, ignore_errors=True)


def run_dns_once(bins, queries_n, warmup):
    """Run one loopback UDP DNS query burst against dnsmasq-rs and capture steady-state RSS."""
    tmp = Path(tempfile.mkdtemp(prefix="owrt-h2h-dns-"))
    procs = []
    try:
        port = free_udp_port()
        log = (tmp / "dnsmasq.log").open("wb")
        p_dns = subprocess.Popen(
            [
                str(bins["dnsmasq-rs"]),
                "--keep-in-foreground",
                "--no-hosts",
                "--no-resolv",
                "--bind-interfaces",
                "--listen-address=127.0.0.1",
                f"--port={port}",
                "--pid-file=",
                "--cache-size=1000",
                "--host-record=bench.test,192.0.2.1",
            ],
            stdout=log,
            stderr=subprocess.STDOUT,
        )
        procs.append(p_dns)

        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.settimeout(1.0)
        try:
            sock.connect(("127.0.0.1", port))
            deadline = time.monotonic() + 5.0
            ready = False
            probe = build_dns_a_query(1, "bench.test")
            while time.monotonic() < deadline:
                if p_dns.poll() is not None:
                    raise RuntimeError(
                        "dnsmasq-rs exited early:\n"
                        + (tmp / "dnsmasq.log").read_text(errors="replace")
                    )
                try:
                    sock.send(probe)
                    rep = sock.recv(512)
                    if dns_reply_matches_a(rep, 1, "192.0.2.1"):
                        ready = True
                        break
                except OSError:
                    time.sleep(0.03)
            if not ready:
                raise TimeoutError("dnsmasq-rs did not answer probe query")

            for i in range(warmup):
                txid = 100 + i
                sock.send(build_dns_a_query(txid, "bench.test"))
                rep = sock.recv(512)
                if not dns_reply_matches_a(rep, txid, "192.0.2.1"):
                    raise RuntimeError("unexpected dnsmasq reply during warmup")

            packets = [build_dns_a_query(1000 + (i & 0x7FFF), "bench.test") for i in range(queries_n)]
            t0 = time.perf_counter_ns()
            for pkt in packets:
                sock.send(pkt)
                rep = sock.recv(512)
                if len(rep) < 16:
                    raise RuntimeError("short dnsmasq reply")
            dt = time.perf_counter_ns() - t0
            us_per_query = (dt / queries_n) / 1000.0
            rss = read_proc_rss(p_dns.pid)
            return {"dns_local_a_udp": us_per_query}, {"dnsmasq-rs": rss}
        finally:
            sock.close()
    finally:
        terminate_procs(procs)
        shutil.rmtree(tmp, ignore_errors=True)


def run_profilers_once(src_dir):
    """Run all built component micro-profilers once and return {suite: {stage: ns_per_op}}."""
    out = {}
    for label, manifest, example, extra_args in PROFILERS:
        mpath = src_dir / manifest
        exe = mpath.parent / "target" / "release" / "examples" / example
        res = subprocess.run([str(exe), *extra_args], capture_output=True, text=True, check=True)
        out[label] = parse_profiler_output(res.stdout)
    return out


def format_spread(stat, unit, decimals=2):
    fmt = f"{{:.{decimals}f}}"
    return f"{fmt.format(stat['median'])} {unit} ({fmt.format(stat['min'])}..{fmt.format(stat['max'])})"


def render_markdown(report):
    lines = [
        f"# Head-to-Head Benchmark: `{report['base']}` vs `{report['head']}`",
        "",
        f"- Runs: `{report['runs']}` interleaved rounds (median and `min..max` spread)",
        f"- Toolchain: `{report['cargo_version']}`",
        "- Scope: laboratory host loopback / micro-profilers (not AX3000T device measurements)",
        "",
    ]
    if report.get("e2e"):
        lines.extend([
            "## End-to-End Loopback Latency (`ubusd-rs` + `rpcd-rs` + `httpd-rs`, plus `dnsmasq-rs`)",
            "",
            "| Case | Base median (min..max) | Head median (min..max) | Speedup |",
            "| --- | ---: | ---: | ---: |",
        ])
        for case, pair in report["e2e"].items():
            b, h = pair["base"], pair["head"]
            sp = b["median"] / h["median"] if h["median"] > 0 else 0.0
            lines.append(
                f"| `{case}` | {format_spread(b, 'us/req', 1)} | {format_spread(h, 'us/req', 1)} | **{sp:.2f}x** |"
            )
        lines.append("")

    if report.get("rss"):
        lines.extend([
            "## Steady-State Daemon RSS (KiB, `/proc/<pid>/status`)",
            "",
            "| Daemon | Base VmRSS (min..max) | Head VmRSS (min..max) | Delta VmRSS | Base VmHWM (min..max) | Head VmHWM (min..max) | Delta VmHWM |",
            "| --- | ---: | ---: | ---: | ---: | ---: | ---: |",
        ])
        for daemon, entry in report["rss"].items():
            br, hr = entry["VmRSS"]["base"], entry["VmRSS"]["head"]
            bh, hh = entry["VmHWM"]["base"], entry["VmHWM"]["head"]
            dr = hr["median"] - br["median"]
            dh = hh["median"] - bh["median"]
            lines.append(
                f"| `{daemon}` | {format_spread(br, 'KiB', 0)} | {format_spread(hr, 'KiB', 0)} | {dr:+.0f} KiB "
                f"| {format_spread(bh, 'KiB', 0)} | {format_spread(hh, 'KiB', 0)} | {dh:+.0f} KiB |"
            )
        lines.append("")

    if report.get("profilers"):
        lines.extend([
            "## Stage Micro-Profilers (ns/op)",
            "",
            "| Profiler | Stage | Base median (min..max) | Head median (min..max) | Speedup |",
            "| --- | --- | ---: | ---: | ---: |",
        ])
        for pname, stages in report["profilers"].items():
            for stage, pair in stages.items():
                b, h = pair["base"], pair["head"]
                sp = b["median"] / h["median"] if h["median"] > 0 else 0.0
                lines.append(
                    f"| `{pname}` | `{stage}` | {format_spread(b, 'ns', 2)} | {format_spread(h, 'ns', 2)} | **{sp:.2f}x** |"
                )
        lines.append("")
    return "\n".join(lines)


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--base", required=True, help="Base Git revision (e.g. main or commit SHA)")
    p.add_argument("--head", required=True, help="Head Git revision (e.g. HEAD or commit SHA)")
    p.add_argument("--out", type=Path, required=True, help="Output directory for summary.json and summary.md")
    p.add_argument("--repo", type=Path, default=REPO_ROOT, help="Git repository path")
    p.add_argument("--runs", type=int, default=5, help="Number of interleaved rounds (default: 5)")
    p.add_argument("--requests", type=int, default=1000, help="Requests per static / 1-call ubus case")
    p.add_argument("--batch-requests", type=int, default=200, help="Requests per 20-call ubus batch case")
    p.add_argument("--dns-queries", type=int, default=3000, help="UDP queries per dnsmasq-rs loopback run")
    p.add_argument("--warmup", type=int, default=50, help="Warmup requests before timing each case")
    p.add_argument(
        "--suite",
        default="all",
        choices=("e2e", "dns", "profilers", "all"),
        help="Which benchmark suite(s) to run (default: all)",
    )
    p.add_argument("--base-dir", type=Path, help="Pre-extracted base source tree (skip git archive)")
    p.add_argument("--head-dir", type=Path, help="Pre-extracted head source tree (skip git archive)")
    p.add_argument("--keep-workdirs", action="store_true", help="Keep extracted git archive snapshots under --out/work")
    args = p.parse_args(argv)

    if args.runs < 1:
        p.error("--runs must be >= 1")

    cargo_ver = check_cargo_toolchain()
    suites = {"e2e", "dns", "profilers"} if args.suite == "all" else {args.suite}

    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    work = out / "work"
    created_work = False

    base_dir = args.base_dir.resolve() if args.base_dir else work / "base"
    head_dir = args.head_dir.resolve() if args.head_dir else work / "head"

    try:
        if not args.base_dir:
            created_work = True
            if base_dir.exists():
                shutil.rmtree(base_dir)
            print(f"[extract] base {args.base} -> {base_dir}", flush=True)
            extract_revision(args.repo, args.base, base_dir)
        if not args.head_dir:
            created_work = True
            if head_dir.exists():
                shutil.rmtree(head_dir)
            print(f"[extract] head {args.head} -> {head_dir}", flush=True)
            extract_revision(args.repo, args.head, head_dir)

        print("[build] base ...", flush=True)
        base_bins = build_bins(base_dir, suites)
        print("[build] head ...", flush=True)
        head_bins = build_bins(head_dir, suites)

        e2e_samples = {"base": {}, "head": {}}
        rss_samples = {"base": {}, "head": {}}
        prof_samples = {"base": {}, "head": {}}

        for r in range(args.runs):
            order = [("base", base_dir, base_bins), ("head", head_dir, head_bins)]
            if r % 2 == 1:
                order.reverse()
            for side, sdir, sbins in order:
                print(f"[run {r + 1}/{args.runs}] {side} ...", flush=True)
                if "e2e" in suites:
                    m, rss = run_e2e_once(sbins, args.requests, args.batch_requests, args.warmup)
                    for k, v in m.items():
                        e2e_samples[side].setdefault(k, []).append(v)
                    for d, vals in rss.items():
                        for rk, rv in vals.items():
                            rss_samples[side].setdefault(d, {}).setdefault(rk, []).append(rv)
                if "dns" in suites:
                    m, rss = run_dns_once(sbins, args.dns_queries, args.warmup)
                    for k, v in m.items():
                        e2e_samples[side].setdefault(k, []).append(v)
                    for d, vals in rss.items():
                        for rk, rv in vals.items():
                            rss_samples[side].setdefault(d, {}).setdefault(rk, []).append(rv)
                if "profilers" in suites:
                    pm = run_profilers_once(sdir)
                    for pname, stages in pm.items():
                        for st, v in stages.items():
                            prof_samples[side].setdefault(pname, {}).setdefault(st, []).append(v)

        e2e_summary = {}
        for k in list(E2E_CASES) + ["dns_local_a_udp"]:
            if k in e2e_samples["base"] and k in e2e_samples["head"]:
                e2e_summary[k] = {
                    "base": summarize(e2e_samples["base"][k]),
                    "head": summarize(e2e_samples["head"][k]),
                }

        rss_summary = {}
        for daemon in ("ubusd-rs", "rpcd-rs", "httpd-rs", "dnsmasq-rs"):
            if daemon in rss_samples["base"] and daemon in rss_samples["head"]:
                entry = {}
                for field in ("VmRSS", "VmHWM"):
                    if field in rss_samples["base"][daemon] and field in rss_samples["head"][daemon]:
                        entry[field] = {
                            "base": summarize(rss_samples["base"][daemon][field]),
                            "head": summarize(rss_samples["head"][daemon][field]),
                        }
                if entry:
                    rss_summary[daemon] = entry

        prof_summary = {}
        for pname, _m, _e, _a in PROFILERS:
            if pname in prof_samples["base"] and pname in prof_samples["head"]:
                stages_out = {}
                for st in prof_samples["base"][pname]:
                    if st in prof_samples["head"][pname]:
                        stages_out[st] = {
                            "base": summarize(prof_samples["base"][pname][st]),
                            "head": summarize(prof_samples["head"][pname][st]),
                        }
                if stages_out:
                    prof_summary[pname] = stages_out

        report = {
            "base": args.base,
            "head": args.head,
            "runs": args.runs,
            "cargo_version": cargo_ver,
            "e2e": e2e_summary,
            "rss": rss_summary,
            "profilers": prof_summary,
        }
        (out / "summary.json").write_text(json.dumps(report, indent=2) + "\n")
        md = render_markdown(report)
        (out / "summary.md").write_text(md + "\n")
        print(md)
    finally:
        if created_work and not args.keep_workdirs and work.exists():
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
