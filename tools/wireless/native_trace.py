#!/usr/bin/env python3
"""Function-entry reachability on a fresh instrumented source copy.

This is not line, branch, thread schedule, kernel or device coverage. Only
named, non-const fn bodies in the explicit scope below have probes. Keep all
measurements on the ordinary, uninstrumented builds.
"""
import argparse
import csv
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from build import source
from check import REPO, check_pins

FN = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?fn\s+(\w+)\b")
MAIN = {"main", "wradio", "run", "poll_timeout_ms", "poll_child_output", "reap_children",
        "process_alive", "prepare_interface_bridge"}
RPC = {"nl80211_phy_path_str", "nl80211_freq2channel", "nl80211_get_txpwrlist_cb",
       "nl80211_get_freqlist_cb", "nl80211_get_modelist_cb"}


def mark(tree):
    files = ["netifd/src/main.rs", "netifd/src/wireless.rs",
             "platform/src/genl.rs", "rpcd/src/iwinfo/netlink.rs", "rpcd/src/iwinfo/nl80211.rs"]
    files.extend(str(p.relative_to(tree)) for p in sorted((tree/"netifd/src/wifi").glob("*.rs"))
                 if p.name != "tests.rs")
    labels = []
    for path in files:
        p = tree/path
        lines = p.read_text().splitlines(keepends=True)
        i = 0
        while i < len(lines):
            text = lines[i]
            i += 1
            if text.strip() == "#[cfg(test)]" and not text.startswith(" "):
                # Out-of-line test module, or an entire test-only top-level
                # function, impl or module in these rustfmt-formatted files.
                if lines[i].strip().endswith(";"):
                    i += 1
                else:
                    while lines[i].rstrip() != "}":
                        i += 1
                    i += 1
                continue
            match = FN.match(text)
            if not match:
                continue
            name = match[1]
            if path.endswith("/main.rs") and "wireless" not in name and name not in MAIN:
                continue
            if path.endswith("/nl80211.rs") and name not in RPC:
                continue
            start = i
            while "{" not in text and not text.strip().endswith(";"):
                text = lines[i]
                i += 1
            if "{" not in text:
                continue  # abstract trait method
            # One marker per body per test process. No identifiers or payloads.
            marker = (" { static FIRST: std::sync::atomic::AtomicBool = "
                      "std::sync::atomic::AtomicBool::new(true); "
                      "if FIRST.swap(false, std::sync::atomic::Ordering::Relaxed) { "
                      f'eprintln!("OWRT_ENTRY_{len(labels)}_END");'
                      " } } ")
            lines[i-1] = text.replace("{", "{"+marker, 1)
            labels.append(("components/"+path, start, name))
        p.write_text("".join(lines))
    return labels


def run(tree, cases, root, report):
    source(tree, False)
    shutil.copytree(REPO/"components/rpcd", tree/"rpcd", ignore=shutil.ignore_patterns("target"))
    acl = Path("packaging/openwrt/owrt-rpcd/files/owrt-rpcd-compat.json")
    (tree.parent/acl.parent).mkdir(parents=True)
    shutil.copyfile(REPO/acl, tree.parent/acl)
    labels = mark(tree)
    groups = {}
    env = dict(os.environ, OWRT_WIFI_ROOT=str(root), OWRT_WIFI_CASES=str(cases),
               OWRT_WIFI_PROJECTED="1", CARGO_NET_OFFLINE="true")
    env.pop("CARGO_BUILD_TARGET", None)
    env.pop("OWRT_WIFI_SWEEP", None)
    for group, crate, selector, target in [
            ("platform", "platform", "genl::", ["--lib"]),
            ("iwinfo", "rpcd", "iwinfo::", ["--bin", "rpcd-rs"]),
            ("projection", "netifd", "wireless::", ["--all-features", "--bin", "netifd-rs"]),
            ("native", "netifd", "wifi::", ["--all-features", "--bin", "netifd-rs"])]:
        cmd = [REPO/"tools/cargo.sh", "test", "--locked", "--manifest-path", tree/crate/"Cargo.toml",
               *target, selector, "--", "--include-ignored", "--nocapture", "--test-threads=1"]
        r = subprocess.run(cmd, cwd=REPO, env=env, text=True, capture_output=True)
        if r.returncode or not re.search(r"test result: ok\. [1-9]\d* passed;", r.stdout):
            raise RuntimeError(r.stdout[-2000:] + r.stderr[-2000:])
        if group == "native":
            assert "test wifi::tests::oracle ... ok" in r.stdout
            assert "128 UCI replays" in r.stderr
        groups[group] = set(map(int, re.findall(r"OWRT_ENTRY_(\d+)_END", r.stderr)))
        print(group, len(groups[group]), "distinct entries", flush=True)
    hit = set.union(*groups.values())
    assert hit and max(hit) < len(labels)
    with report.open("x") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(["path", "line", "fn", "entered", *groups])
        for i, label in enumerate(labels):
            writer.writerow([*label, int(i in hit), *(int(i in ids) for ids in groups.values())])
    print(len(hit), "/", len(labels), "selected named bodies entered")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("release", type=Path)
    p.add_argument("cases", type=Path)
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    check_pins(args.release.resolve())
    if not (args.cases/"uci.cases").is_file():
        p.error("run check.py --projected first")
    with tempfile.TemporaryDirectory(prefix="wifi-reach-") as work:
        tree = Path(work).resolve()/"components"
        tree.mkdir()
        run(tree, args.cases.resolve(), args.release.resolve(), args.out)
