"""Offline UCI CLI and reload normalization checks, not a transport/image test.

python3 -B tools/audit/check_uci.py REF NEW_OUTPUT
REF contains codeload tar.gz archives of openwrt/{uci,libubox} at
66127cd7 and 7dd12784 respectively, named uci.tar.gz and libubox.tar.gz.
Use Linux CI, Python 3.10+, cc and the pinned toolchain. For the SDK set
CARGO_BUILD_TARGET, CC_aarch64_unknown_linux_musl and the QEMU runner.
"""
import argparse
from hashlib import md5
import os
from pathlib import Path
import subprocess as sp
import sys

from offline import ROOT, cargo, snapshot, upstream

sys.path.insert(0, str(ROOT / "tools"))
import r1_reference_oracle as oracle
import r1_candidate_check as candidate


def build_reference(source, out, target):
    upstream(out / "uci", source / "uci.tar.gz",
             "efcddf2f6b223368b5e9e9543885f8b733bdfddca3acffcdcde8e916903599e6")
    upstream(out / "libubox", source / "libubox.tar.gz",
             "f4d6b5511e66b56027ba818d2a0e1dfe544077909d54921ad7a27b37abbb3719")
    (out / "uci/uci_config.h").touch()
    cc = [os.environ["CC_aarch64_unknown_linux_musl"], "-static"] if target else ["cc"]
    exe = out / "uci-c"
    sp.run([
        *cc, "-std=gnu99", "-O2", "-ffunction-sections", "-fdata-sections",
        "-I.", "-Iuci", '-DUCI_PREFIX=""',
        *(f"uci/{u}.c" for u in "cli libuci file util delta parse blob".split()),
        *(f"libubox/{u}.c" for u in "blob blobmsg utils".split()),
        "-Wl,--gc-sections", "-o", exe,
    ], cwd=out, check=True)
    return exe


def cli_matrix(root, runner, c, rust):
    config, delta = root / "config", root / "delta"
    config.mkdir()
    delta.mkdir()

    def run(exe, args):
        # Same argv[0], including errors; never use a system UCI directory.
        argv = [*runner, "-0", "uci", exe] if runner else ["uci"]
        proc = sp.run([*argv, "-c", config, "-C", "", "-t", delta, *args],
                      executable=None if runner else exe, capture_output=True, timeout=10)
        return proc.returncode, proc.stdout, proc.stderr

    total = 0
    for size in (0, 1, 7, 8, 15, 16, 31, 32, 55, 56, 63, 64, 65, 255, 1024, 8192):
        data = (b"config interface 'lan'\n option proto 'static'\n option text \"a''b\xff\"\n"
                b" list dns 'plain'\n list dns 'two words'\n list dns \"x'y\"\n"
                b"config device\n option name 'br-lan'\n"
                b"config interface\n option proto 'dhcp'\n option note '" + b"B" * size +
                b"'\nconfig interface 'wan'\n list dns 'foo'\nconfig interface\n list dns 'foo'\n")
        (config / "net").write_bytes(data)
        for command in (
            "show net", "-X show net", "-d :: show net", "show net.lan", "show net.lan.text",
            "show net.@interface[1]", "show net.@interface[-1].dns", "get net.lan.text",
            "get net.lan.dns", "-d :: get net.lan.dns", "export net", "-N export net",
            "-q show net.nope", "-q get net.@device[1].name", "show net.@interface[1].note",
        ):
            expected = run(c, command.split())
            # Assigning an empty scalar removes the option (including the size=0 row).
            missing = command.startswith("-q") or (size == 0 and command.endswith(".note"))
            if (expected[0] != int(missing) or bool(expected[1]) == missing
                    or expected != run(rust, command.split())):
                raise ValueError((size, command, "unexpected status or CLI bytes"))
            total += 1
        if list(delta.iterdir()) or (config / "net").read_bytes() != data:
            raise ValueError("modified fixture")
    return total


def record_only(crate):
    """In the archived copy, record dispatches locally *instead of* opening a bus."""
    src = crate / "src/engine.rs"
    original = src.read_text()
    start = original.index("fn dispatch(")
    end = original.index("\n}\n", start) + 2
    signature = original[start:original.index("{", start)]
    stub = r'''{
    let _ = (cancelled, bus);
    let mut log = OpenOptions::new().create(true).append(true)
        .open(settings.path("/tmp/r1-delivery.log")).unwrap();
    log.write_all(package.as_bytes()).unwrap();
    log.write_all(b"\t0\n").unwrap();
    Ok(Delivery::Success(0))
}'''
    text = original[:start] + signature + stub + original[end:]
    if "Connection::connect" in text or text.count(stub) != 1:
        raise ValueError("unexpected dispatch implementation")
    src.write_text(text)


def normalize(root, entries, cli):
    observed = {}
    for name, token in sorted(entries.items()):
        cmd = [*cli, "-c", root / "etc/config", "-C", root / "var/run/uci",
               "-t", root / "delta", "show", name]
        result = sp.run(cmd, capture_output=True, timeout=10)
        empty = token == "<EMPTY>"
        if result.returncode != int(empty) or bool(result.stdout) == empty:
            raise ValueError((name, result.returncode, result.stdout, result.stderr))
        observed[name] = md5(result.stdout).hexdigest()
    return observed


def encode(items):
    return "".join(f"{digest}  /var/run/config.check/{name}\n"
                   for name, digest in items.items()).encode()


def check(root, command, case, cli):
    root.mkdir()
    (root / "delta").mkdir()
    given = case["given"]
    lookups = given.get("uci_lookups")
    before = {}
    path = root / "var/run/config.md5"
    if given["baseline"] is not None:
        oracle.write_config_set(root, given["baseline"], {}, lookups)
        before = normalize(root, given["baseline"], cli)
        path.write_bytes(encode(before))
    comment = "comment-only final form" if case["id"].startswith("c09-") else None
    oracle.write_config_set(root, given["etc_config"], given["var_run_uci"], lookups, comment)
    expected = case["expect"]
    after = normalize(root, expected["baseline"], cli)
    changed = [key for key, digest in before.items() if after.get(key) != digest]
    if changed != expected["events"]:
        raise ValueError((case["id"], changed, expected["events"]))
    for previous, events in ((before, changed), (after, [])):
        oracle.write_statuses(root, [])
        run = sp.run([*command, "--root", root, "--trace-stderr"],
                     capture_output=True, timeout=10, check=True)
        traces = candidate.parse_traces(run.stderr)
        received = oracle.read_deliveries(root)
        result = dict(exit_status=run.returncode, deliveries=received, traces=traces,
                      baseline=oracle.parse_baseline(root))
        exp = {"events": events, "baseline": expected["baseline"]}
        if (path.read_bytes() != encode(after)
                or not oracle.case_matches({"expect": exp}, result)
                or not candidate.trace_matches(result, events, len(previous))):
            raise ValueError((case["id"], traces, received))
    return len(changed), len(encode(after))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("reference", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--candidate", default="HEAD")
    args = p.parse_args()
    if os.path.lexists("/tmp/.uci"):
        raise ValueError("run on a disposable Linux CI host without UCI deltas")
    out = args.output.resolve()
    out.mkdir()
    target = os.environ.get("CARGO_BUILD_TARGET", "")
    if target not in ("", "aarch64-unknown-linux-musl"):
        raise ValueError(target)
    runner = [os.environ["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER"]] if target else []
    c = build_reference(args.reference, out, target)
    cases = ROOT / "tests/reference/config-change-dispatch/cases"
    fixtures, problems = oracle.load_reference_cases(cases)
    if problems or len(fixtures) != 11:
        raise ValueError(problems or "incomplete reference matrix")
    for label, rev in [("old", "v0.4.1"), ("new", args.candidate)]:
        tree = out / label
        sha = snapshot(tree, rev, "components/platform", "components/ubus",
                       "components/uci", "components/reload-config")
        uci, reload = tree / "components/uci", tree / "components/reload-config"
        cargo(uci, "build", "--release", "--quiet", "--bin", "uci-rs")
        cli = cli_matrix(tree, runner, c, uci / "target" / target / "release/uci-rs")
        record_only(reload)
        cargo(reload, "build", "--release", "--quiet")
        command = [*runner, reload / "target" / target / "release/reload-config-rs"]
        values = [check(tree / item["id"], command, item, [*runner, c]) for item in fixtures]
        print(sha, cli, "CLI calls,", len(values), "cases + repeat, events/bytes:",
              *map(sum, zip(*values, strict=True)))


if __name__ == "__main__":
    main()
