"""Reproduce the *observed* part of the invariant ledger. Run from repo root."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile


# Explicit selections: library/in-process callback tests, not daemon runs.
# No router, SSH, privileged integration tests or live service dependencies.
TARGETS = {
    ("components/platform", ""): r".*(?:matches_linux_sdk|matches_the_sdk_layout|ifreq_puts|too_long_name)",
    ("components/dnsmasq/platform", ""): r".*verified_sdk_lp64_layout",
    ("components/ubus", ""): r"(?:blob|convert|digest|json)::",
    ("components/uci", ""): r"(?:file|model|ops|parse|read_cache|show)::",
    ("components/ubusd", "ubusd-rs"): r"obj::",
    ("components/reload-config", "reload-config-rs"): r"(?:json|md5|engine|trace)::",
    ("components/logd", "logd-rs"): r"(?:frame|ring)::",
    ("components/odhcpd", ""): r"(?:dhcpv6|router)::",
    ("components/odhcpd", "odhcpd-rs"): r"tests::(?:finite_prefix|only_transient)",
    ("components/fw4", ""): r"(?:emit|ip|parse|sections|val|offload_policy|uci)::",
    ("components/httpd", "httpd-rs"): r"http::tests::(?:date_roundtrip|overflowing_http_dates|html_escape|connection_header|header_names|header_controls)",
    ("components/procd", ""): r"(?:inittab|instance::dump_tests|jsonscript)::",
    ("components/rpcd", "rpcd-rs"): r"(?:glob|reply)::",
    ("components/netifd", "netifd-rs"): r"(?:ip|prefix_status_tests|proto::prefix6_tests|config|interface)::",
    ("components/dnsmasq", ""): (
        r"(?:config::(?:dhcp|dns|edns|records|scalar|domains|synth_domain|dhcp_network)|"
        r"dhcp::(?:allocation|context|lease|packet|pxe|reply|request|state)|"
        r"dns::(?:wire|cache|cache_reply|doctor|edns_policy|lease_names|local|process|"
        r"query_policy|reply|resilience|routing|interface_records|loop_detect)|sorting|hosts)::"
    ),
    ("components/dnsmasq", "dnsmasq-rs"): r"daemon::tests::(?:interface_dad_deadline|neighbor_deadline|owner_runnable_overrides|runtime_gate_accepts)",
    ("tools/benchmark", "owrt-benchmark"): r"(?:child_cpu|event_evidence|fw4_output|reload_exec)::",
    ("tools/owrt-tools", "owrt-tools"): r"bench::(?:candidate|stats|mt)::",
}


def run(args, **kw):
    try:
        return sp.check_output(args, timeout=300, **kw)
    except sp.CalledProcessError as error:
        print(error.stdout.decode(errors='replace')[-1600:], file=sys.stderr)
        raise


def executable(directory, binary):
    args = ["cargo", "rustc", "--locked", "--offline", "--profile", "test",
            "--manifest-path", directory + "/Cargo.toml",
            *(["--bin", binary] if binary else ["--lib"]), "--message-format=json",
            "--", "-Cinstrument-coverage", "-Cdebuginfo=0"]
    artifacts = map(json.loads, run(args).splitlines())
    exe, = [x["executable"] for x in artifacts if x.get("executable") and x["profile"]["test"]]
    return exe


def observe(directory, binary, pattern):
    name = binary or directory.replace("/", "-")
    with tempfile.TemporaryDirectory() as work:
        tmp = Path(work).resolve()
        exe = executable(directory, binary)
        listing = run([exe, "--list", "--format", "terse"]).decode().splitlines()
        ignored = run([exe, "--list", "--format", "terse", "--ignored"]).decode().splitlines()
        selected = sorted(x[:-6] for x in set(listing) - set(ignored)
                          if x.endswith(": test") and re.match(pattern, x))
        if not selected:
            raise RuntimeError(f"empty selection: {name}")
        raw, profile = tmp / "raw", tmp / "indexed"
        env = dict(os.environ, TMPDIR=str(tmp), LLVM_PROFILE_FILE=str(raw))
        result = run([exe, "--test-threads=1", "--exact", *selected], cwd=directory, env=env)
        if f"test result: ok. {len(selected)} passed;".encode() not in result:
            raise RuntimeError(f"incomplete selection: {name}")
        run(["llvm-profdata", "merge", "-sparse", str(raw), "-o", str(profile)])
        export = run(["llvm-cov", "export", exe, "-instr-profile=" + str(profile)], cwd=directory)
        data, = json.loads(export)["data"]
    print(f"{name}: {len(selected)}/{len(listing)}", flush=True)
    # Store only source coordinates: no machine paths, timing or test payloads.
    entries = {}
    for unit in data["files"]:
        path = (Path(directory) / unit["filename"]).resolve()
        if path.is_relative_to(Path.cwd()) and path.is_file():
            key = path.relative_to(Path.cwd()).as_posix()
            entries[key] = {
                "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
                "sites": [(line, col, bool(count)) for line, col, count, mapped, start, gap
                          in unit["segments"] if mapped and start and not gap],
            }
    return {"selected": selected, "listed": len(listing), "files": entries}


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: python3 tools/invariants/coverage.py OUTSIDE_REPO_DIR")
    out = Path(sys.argv[1]).resolve()
    if out.is_relative_to(Path.cwd()):
        raise SystemExit("choose a scratch directory outside the checkout")
    out.mkdir(parents=True, exist_ok=True)
    if "huacnlee/cargo" not in run(["cargo", "-V"]).decode():
        raise SystemExit("use the repository build host/toolchain")
    os.environ["LLVM_PROFILE_FILE"] = os.devnull
    os.environ["CARGO_INCREMENTAL"] = "0"
    os.environ["CARGO_BUILD_JOBS"] = "2"
    for (directory, binary), pattern in TARGETS.items():
        name = binary or directory.replace("/", "-")
        observed = observe(directory, binary, pattern)
        (out / (name + ".json")).write_text(json.dumps(observed, separators=(",", ":"), sort_keys=True))


if __name__ == "__main__":
    main()
