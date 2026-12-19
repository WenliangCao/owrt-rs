#!/usr/bin/env python3
"""Run the C differentials: the Rust components against the stock C programs.

Every gate starts the stock program and the candidate in copies of the exact
OpenWrt rootfs, inside private namespaces, gives both the same input and
compares what they do. No router is contacted. docs/C_DIFFERENTIALS.md tells
how to prepare the inputs directory and what each gate covers.

Usage: sudo python3 tools/c_differential.py --inputs DIR --out NEWDIR [gate ...]
       ... --prove-red   run each gate with a deliberately wrong candidate and
                         demand that it fails
Exit status: 0 all passed, 1 a gate failed, 2 nothing usable was run.
"""
import argparse
import datetime
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time

TOOLS = Path(__file__).resolve().parent
SPEC = TOOLS.parent / "packaging/image/native-25.12.6.json"
# The firewall4 revision inside OpenWrt 25.12.6; its tests define the output.
FIREWALL4 = "b6e51575"

# gate -> (text in the candidate, same-length replacement, what its log must
# then say). Each one changes something a client sees; the third item proves
# that the gate saw it and did not just break down.
WRONG = {
    "uci": (b"Invalid argument", b"Invalid argumenz", "uci: Invalid argumenz"),
    "fw4": (b"chain input", b"chain inpux", "chain inpux"),
    "logd": (b"priority", b"prioritz", '"prioritz"'),
    "httpd": (b"Not Found", b"Not Fount", "Not Fount"),
    "rpcd-core": (b"ubus_rpc_session", b"ubus_rpc_sessioz", "ubus_rpc_sessioz"),
    "rpcd-plugins": (b"packagelist", b"packagelisz", "packagelisz"),
    "rpcd-luci": (b"dhcp_leases", b"zhcp_leases", '"zhcp_leases"'),
    "ubusd": (b"ubus.object.add", b"ubus.object.adz", "+adds_seen: 0"),
    "ubusd-user": (b"ubus.object.add", b"ubus.object.adz", "+adds_seen: 0"),
    "reload-config": (b"config.change", b"config.chanqe", "FAIL "),
    "procd": (b"threshold", b"zhreshold", "ubus replies differ"),
    "odhcpd": (b"zonename", b"zonenamz", "Rust <absent>"),
    "netifd": (b"l3_device", b"l3_devicz", "l3_devicz"),
}


def gates(i, out, binary):
    """name -> (component, command, extra environment)."""
    # The scripts copy these with `cp -a`, which would copy a link as a link.
    root, examples = (i / "rootfs").resolve(), (i / "examples").resolve()
    now = datetime.datetime.now(datetime.timezone.utc).isoformat()
    ident = ["--image-id", "openwrt-25.12.6", "--recorded-at", now]
    py = [sys.executable, "-B"]
    return {
        "uci": ("uci", [*py, TOOLS / "r16_uci_check.py", root, binary["uci"]], {}),
        "fw4": ("fw4", [*py, TOOLS / "r09_fw4_check.py", i / "firewall4", binary["fw4"]], {}),
        "logd": ("logd", [*py, TOOLS / "r15_logd_check.py", "--rootfs", root, "--candidate", binary["logd"],
                          "--output", out / "logd.json", *ident], {}),
        "httpd": ("httpd", [*py, TOOLS / "r14_httpd_check.py", "--rootfs", root, "--candidate", binary["httpd"],
                            "--output", out / "httpd.json", *ident], {}),
        "rpcd-core": ("rpcd", [*py, TOOLS / "r17_rpcd_core_check.py", root, binary["rpcd"]], {}),
        "rpcd-plugins": ("rpcd", [*py, TOOLS / "r18_rpcd_plugins_check.py", root, binary["rpcd"]], {}),
        "rpcd-luci": ("rpcd", [*py, TOOLS / "r19_lucirpc_check.py", root, binary["rpcd"]], {}),
        "ubusd": ("ubusd", ["sh", TOOLS / "r36_ubusd_diff.sh", root, binary["ubusd"], out / "ubusd"],
                  {"HELPERS": out / "helpers"}),
        "ubusd-user": ("ubusd", ["sh", TOOLS / "r36_ubusd_diff.sh", root, binary["ubusd"], out / "ubusd-user"],
                       {"HELPERS": out / "helpers", "DAEMON_USER": "ubus"}),
        "reload-config": ("reload-config", [*py, TOOLS / "r1_candidate_check.py", "--rootfs", root,
                          "--candidate", binary["reload-config"],
                          "--cases", TOOLS.parent / "tests/reference/config-change-dispatch/cases",
                          "--output", out / "reload-config.json", "--receiver", examples / "owrt-benchmark", *ident], {}),
        "procd": ("procd", ["sh", TOOLS / "r65_procd_diff.sh", root, binary["procd"], out / "procd", examples], {}),
        "odhcpd": ("odhcpd", [*py, TOOLS / "odhcpd_compare.py", "--rootfs", root, "--daemon", binary["odhcpd"],
                              "--out", out / "odhcpd"], {}),
        "netifd": ("netifd", ["bash", TOOLS / "netifd_suite.sh", root, binary["netifd"], out / "netifd", examples],
                   {"NETWORK_CONFIG": i / "network", "WIRELESS_CONFIG": i / "wireless"}),
    }


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check_reference(inputs, components, wanted):
    """The C side must be the program of the image, or the result means nothing."""
    problems = []
    for name, c in components.items():
        path = inputs / "rootfs" / c["path"].lstrip("/")
        if not path.is_file() or sha256(path) != c["stock_sha256"]:
            problems.append(f"{path} is not the stock {name}")
    if "fw4" in wanted:
        source = inputs / "firewall4"
        git = ["git", "-c", f"safe.directory={source}", "-C", str(source)]
        head = subprocess.run([*git, "rev-parse", "HEAD"], capture_output=True, text=True).stdout
        dirty = subprocess.run([*git, "status", "--porcelain"], capture_output=True, text=True).stdout
        if not head.startswith(FIREWALL4) or dirty:
            problems.append(f"{source} is not a clean checkout of firewall4 {FIREWALL4}")
    return problems


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--inputs", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--prove-red", action="store_true")
    p.add_argument("gates", nargs="*")
    a = p.parse_args()
    if sys.platform != "linux" or os.geteuid() or Path("/etc/openwrt_release").exists():
        p.error("run as root on a Linux build host, never on a router")
    inputs, out = a.inputs.resolve(), a.out.resolve()
    components = json.loads(SPEC.read_text())["components"]
    binary = {name: inputs / "bin" / c["binary"] for name, c in components.items()}
    known = list(gates(inputs, out, binary))
    if unknown := set(a.gates) - set(known):
        p.error("unknown gate: " + " ".join(sorted(unknown)) + "; known: " + " ".join(known))
    wanted = a.gates or known
    if problems := check_reference(inputs, components, wanted):
        print("\n".join(problems), file=sys.stderr)
        raise SystemExit(2)
    out.mkdir(mode=0o700, parents=True)
    subprocess.run(["sh", TOOLS / "r36_build_helpers.sh", out / "helpers"], check=True, stdout=subprocess.DEVNULL)
    results = {}
    for name in wanted:
        component, command, extra = gates(inputs, out, binary)[name]
        candidate = binary[component]
        if a.prove_red:
            text, replacement, evidence = WRONG[name]
            data = candidate.read_bytes()
            if text not in data:
                raise SystemExit(f"{name}: {text!r} is not in the candidate; choose another text in WRONG")
            candidate = out / "wrong" / name / candidate.name
            candidate.parent.mkdir(parents=True)
            candidate.write_bytes(data.replace(text, replacement))
            candidate.chmod(0o755)
            _, command, extra = gates(inputs, out, {**binary, component: candidate})[name]
            if name == "netifd":
                extra = {**extra, "SUBSET": "r49"}
        started = time.monotonic()
        with (out / f"{name}.log").open("wb") as log:
            rc = subprocess.run(
                ["unshare", "--mount", "--net", "--pid", "--fork", "--kill-child=KILL", "--mount-proc",
                 "sh", "-c", 'ip link set lo up && exec "$@"', "sh", *map(str, command)],
                cwd=out, env={**os.environ, **{k: str(v) for k, v in extra.items()}},
                stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT).returncode
        ok = rc == 0
        if a.prove_red:
            ok = rc == 1 and evidence in (out / f"{name}.log").read_text(errors="replace")
        results[name] = {"exit": rc, "ok": ok, "candidate_sha256": sha256(candidate)}
        (out / "results.json").write_text(json.dumps(results, indent=2) + "\n")
        print(f"{name:14} {'ok' if ok else 'FAILED':7} exit={rc} {time.monotonic() - started:5.0f}s", flush=True)
        if not ok:
            print("    " + "\n    ".join((out / f"{name}.log").read_text(errors="replace").splitlines()[-20:]))
    bad = [name for name, r in results.items() if not r["ok"]]
    print(f"{len(results)} of {len(known)} gates run, {len(bad)} failed" + (": " + " ".join(bad) if bad else ""))
    raise SystemExit(1 if bad else 0)


if __name__ == "__main__":
    main()
