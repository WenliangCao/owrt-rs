#!/usr/bin/env python3
"""Compare odhcpd-rs with the exact C odhcpd, packet by packet.

`odhcpd_baseline.py` records what one daemon answers. This script runs every
case of it once with the C daemon of the rootfs and once with the candidate,
then compares each reply. A difference fails the run unless ACCEPTED lists it
with both observed values; an ACCEPTED entry that no longer occurs fails too,
so the list cannot go stale. `docs/decisions/0023-odhcpd-observable-differences.md`
gives the reason for each entry.

Usage: odhcpd_compare.py --rootfs DIR --daemon ELF --out NEWDIR [--cases ...]
       odhcpd_compare.py --compare-only --out DIR [--cases ...]
Needs Linux root. Each side runs in its own private namespaces.
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys

from odhcpd_baseline import C_SHA, C_SHA_7, Fixture

# The same missed request on both sides would otherwise look like a match.
CASES = {"baseline": 19, "finite": 13, "deprecated": 9, "link": 8, "control": 9, "reject": 9, "fable": 21}
LIFETIMES = {"preferred", "valid", "t1", "t2"}
ABSENT, ANSWERED, SILENT = "<absent>", "<answered>", "<silent>"

# case -> {path: (C, Rust)}
ACCEPTED = {
    "finite": {
        # Release frees the prefix at once; C keeps it until its 1 s sweep.
        "finite_rebound/options/25/items/0/prefix": ("fd12:3456:789a:8::", "fd12:3456:789a:4::"),
        "pd_prefix_race/options/25/items/0/prefix": ("fd12:3456:789a:c::", "fd12:3456:789a:8::"),
        "shortened_renew/options/25/items/0/prefix": ("fd12:3456:789a:8::", "fd12:3456:789a:4::"),
    },
    "link": {
        # Rust follows a recreated interface without waiting for netifd.
        "new_ifindex_rs": (SILENT, ANSWERED),
        "new_link_local_rs": (SILENT, ANSWERED),
        "enhancements/ifindex_without_provider_rebind": (False, True),
        "enhancements/link_local_without_provider_rebind": (False, True),
    },
    "control": {
        # Rust subscribes and dumps again after ubusd restarts.
        "dns_after_bus_reconnect/options/23/hex": (
            "fd123456789a00000000000000000054", "fd123456789a00000000000000000055"),
        "enhancements/bus_restored_object": (False, True),
        "enhancements/bus_restored_dump": (False, True),
        "enhancements/bus_restored_dns": (False, True),
    },
    "reject": {
        # Malformed packets are dropped whole; C answers what it could parse.
        "short_ia": (ANSWERED, SILENT),
        "truncated_option": (ANSWERED, SILENT),
        # Modes this port does not implement stop the daemon at startup.
        **{"enhancements/reject_" + mode: (False, True) for mode in (
            "maindhcp", "ra_relay", "ra_hybrid", "dhcpv6_relay", "dhcpv6_hybrid", "ndp_relay", "master")},
    },
    "fable": {
        # Two sections on one device: Rust refuses the reload and keeps its
        # service; C runs both and the empty one answers the Renew.
        "f2_rejected_reload_rs/flags": (0x40, 0xc0),
        "f2_original_binding/options/3/items/0/status": (3, ABSENT),
        "f2_original_binding/options/3/items/0/code": (13, 5),
        "f2_original_binding/options/3/items/0/address": (ABSENT, "2001:db8:1::9ed"),
        "f2_original_binding/options/3/items/0/preferred": (ABSENT, 43200),
        "f2_original_binding/options/3/items/0/valid": (ABSENT, 43200),
        "f2_original_binding/options/3/items/1": (ABSENT, {
            "code": 5, "address": "fd12:3456:789a::9ed", "preferred": 43200, "valid": 43200}),
        "f2_original_binding/options/3/t1": (0, 1350),
        "f2_original_binding/options/3/t2": (0, 2160),
        "checks/f2_original_binding": (False, True),
    },
}


def canonical(value):
    """Drop the transaction id and the raw bytes of options decoded by field."""
    if isinstance(value, dict):
        decoded = len(value) > 2
        return {k: canonical(v) for k, v in value.items()
                if k != "xid" and not (k == "hex" and decoded)}
    if isinstance(value, list):
        return [canonical(v) for v in value]
    return value


def reply(event):
    """One reply as comparable data: options keyed by code, order kept aside."""
    if event.get("timeout"):
        return SILENT
    decoded = canonical(event["decoded"])
    options = decoded.pop("options", [])
    key = "code" if any("code" in o for o in options) else "type"
    codes = [o[key] for o in options]
    labels = [str(c) if codes.count(c) == 1 else f"{c}.{codes[:i].count(c)}" for i, c in enumerate(codes)]
    return {**decoded, "source": event.get("source"), "order": codes, "options": dict(zip(labels, options))}


def differences(c, rust, path, jitter):
    if isinstance(c, list) and isinstance(rust, list):
        c, rust = dict(enumerate(c)), dict(enumerate(rust))
    if isinstance(c, dict) and isinstance(rust, dict):
        for key in [*c, *(k for k in rust if k not in c)]:
            yield from differences(c.get(key, ABSENT), rust.get(key, ABSENT), f"{path}/{key}", jitter)
        return
    if c == rust and type(c) is type(rust):
        return
    # Kernel lifetimes count down while the two runs take their own time.
    if jitter and path.rsplit("/", 1)[-1] in LIFETIMES and type(c) is type(rust) is int and c and rust \
            and abs(c - rust) <= jitter:
        return
    if SILENT in (c, rust) and c != rust:
        c, rust = (v if v == SILENT else ANSWERED for v in (c, rust))
    yield path, (c, rust)


def expected_differences(case, c, rust):
    identity = c["events"]["identity"]
    reference = identity["sha256"]
    if (reference not in (C_SHA, C_SHA_7) or identity["reference_sha256"] != reference
            or rust["events"]["identity"]["reference_sha256"] != reference):
        raise ValueError("mismatched odhcpd reference identity")
    accepted = ACCEPTED.get(case, {})
    if case == "finite":
        # Until f2d9ebda C also routed /62s outside the /64 GUA pool.
        # Demand the actual two delegated routes before testing expiry.
        check_pd_routes(c, legacy=reference == C_SHA)
        check_pd_routes(rust, legacy=False)
        if reference == C_SHA:
            return {**accepted, "enhancements/expiry_no_old_pd_route": (False, True)}
    return accepted


def check_pd_routes(side, *, legacy):
    events = side["events"]
    assigned = [f"{item['prefix']}/{item['length']}" for key in ("finite_rebound", "pd_prefix_race")
                for item in Fixture.ia_items(events[key], 25) if item.get("valid", 0) > 0]
    # The old reference leaked exactly the routes into the first GUA pool.
    # The two bogus routes into the replacement pool did expire normally.
    stale = ["2001:db8:1:8::/62", "2001:db8:1:c::/62"] if legacy else []
    extra = ["2001:db8:2:8::/62", "2001:db8:2:c::/62"] if legacy else []

    def matches(snapshot, wanted):
        routes = [r for r in events[snapshot]["routes"]
                  if r.get("gateway") == "fe80::2" or r["dst"].endswith("/62")]
        return (all(r.get("gateway") == "fe80::2" and r["dev"] == "br-lan" for r in routes)
                and sorted(r["dst"] for r in routes) == sorted(wanted))

    if (len(assigned) != 2 or len(set(assigned)) != 2
            or not matches("before_expiry", assigned + stale + extra)):
        raise ValueError(f"delegated routes do not match: assigned {assigned}, see before_expiry")
    expired = not stale
    if (not matches("after_expiry_before_packet", stale)
            or side["enhancements"]["expiry_no_old_pd_route"] is not expired):
        raise ValueError("unexpected expiry routes, see after_expiry_before_packet")


def compare(case, c, rust):
    """Return the reply count, unexpected differences, stale entries and exception count."""
    packets = [{k: reply(e) for k, e in side["events"].items() if isinstance(e, dict) and "sent_ns" in e
                and ("decoded" in e or e.get("timeout"))} for side in (c, rust)]
    if len(packets[0]) != CASES[case]:
        raise ValueError(f"{case}: expected {CASES[case]} C replies or timeouts, got {len(packets[0])}")
    found = {}
    extras = [s.get("enhancements") or {} for s in (c, rust)]
    # The candidate repeats its enhancements as checks; the C side does not.
    checks = [{k: v for k, v in s["checks"].items() if k not in extras[0]} for s in (c, rust)]
    for label, pair in (("", packets), ("checks/", checks), ("enhancements/", extras)):
        for name in [*pair[0], *(k for k in pair[1] if k not in pair[0])]:
            values = [side.get(name, ABSENT) for side in pair]
            found.update(differences(*values, label + name, 3 if case == "finite" else 0))
    accepted = expected_differences(case, c, rust)
    unexpected = {p: v for p, v in found.items() if accepted.get(p) != v}
    stale = {p: v for p, v in accepted.items() if p not in found}
    return len(packets[0]), unexpected, stale, len(accepted)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--rootfs", type=Path)
    p.add_argument("--daemon", type=Path)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--cases", nargs="+", choices=CASES, default=CASES)
    p.add_argument("--compare-only", action="store_true", help="compare the results an earlier run left in --out")
    a = p.parse_args()
    if not a.compare_only:
        if not a.rootfs or not a.daemon:
            p.error("--rootfs and --daemon are required")
        a.out.mkdir(mode=0o700, parents=True, exist_ok=False)
    failed = False
    for case in a.cases:
        sides = []
        for side, extra in (("c", []), ("rs", ["--daemon", str(a.daemon)])):
            out = a.out / f"{side}-{case}"
            if not a.compare_only:
                with (a.out / f"{side}-{case}.log").open("wb") as log:
                    # A failed protocol check is compared below; a run that
                    # did not finish is refused.
                    subprocess.run([sys.executable, str(Path(__file__).with_name("odhcpd_baseline.py")),
                                    "--rootfs", str(a.rootfs), "--out", str(out), "--case", case, *extra],
                                   stdout=log, stderr=subprocess.STDOUT)
            results = json.loads((out / "results.json").read_text())
            if not results["events"].get("complete", results.get("complete")):
                raise SystemExit(f"{case}: the {side} run did not finish; see {out}")
            sides.append(results)
        bad = [name for name, ok in sides[1]["checks"].items() if not ok]
        count, unexpected, stale, accepted = compare(case, *sides)
        for path, (c, rust) in unexpected.items():
            print(f"DIFF  {case} {path}\n      C    {c}\n      Rust {rust}")
        for path in stale:
            print(f"STALE {case} {path}: accepted difference no longer occurs")
        for name in bad:
            print(f"FAIL  {case} {name}: protocol check fails with the candidate")
        ok = not (unexpected or stale or bad)
        failed |= not ok
        print(f"{'ok' if ok else 'FAILED':7}{case}: {count} replies compared, "
              f"{accepted} accepted differences")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
