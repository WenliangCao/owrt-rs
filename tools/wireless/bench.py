#!/usr/bin/env python3
"""Measure a shared unit (not the whole handler) and count external effects."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import resource
import shutil
import statistics
import subprocess
import tempfile
import time

from build import source
from check import HERE, REPO, check_pins


def compile_example(temp, base):
    package = temp/("before" if base else "after")
    package.mkdir()
    source(package, base)
    if base:
        # Declare the diagnostic cfg without enabling it or touching production code.
        manifest = package/"netifd/Cargo.toml"
        manifest.write_text(manifest.read_text().replace("[features]", "[features]\nwireless-native = []"))
    dest = package/"netifd/examples"
    shutil.copyfile(HERE/"profile.rs", dest/"wireless-profile.rs")
    shutil.copytree(REPO/"components/rpcd/examples/profile_support", dest/"profile_support")
    subprocess.run([REPO/"tools/cargo.sh", "build", "--locked", "--release", "--example",
                    "wireless-profile", "--manifest-path", package/"netifd/Cargo.toml",
                    *([] if base else ["--features", "wireless-native"])], check=True, cwd=REPO)
    return package/"netifd/target/release/examples/wireless-profile"


def effects(cases, file):
    records = json.loads((cases/"fixtures.json").read_bytes())
    writer = csv.writer(file, lineterminator="\n")
    direct = json.loads((cases/"wdev.json").read_bytes())
    # Rows are calls at mocked OS boundaries, not measured execve or latency.
    # Do not silently credit the four fail-closed cases with evaded work.
    writer.writerow(("case verdict legacy_handler legacy_iw_phy legacy_wdev_mac legacy_wdev_set "
                     "legacy_mesh_probe legacy_self_ubus legacy_wpad_config legacy_files "
                     "native_mesh_probe native_direct_iw native_wpad_config").split())
    for row in records:
        expected = row["expected"]
        cmd = expected["commands"]
        calls = expected["calls"]
        iw = sum(c.startswith("iw ") for c in cmd)
        mac = sum(" get_macaddr " in c for c in cmd)
        wdev = sum(" set_config " in c for c in cmd)
        mesh = sum("mesh" in c and "wpa_supplicant" in c for c in cmd)
        local = sum(c[0] == "network.wireless" for c in calls)
        assert iw+mac+wdev+mesh == len(cmd), cmd
        name = row["name"]
        ok = name not in ("adhoc-secured", "mesh-secured", "sta-compat", "sta-mixed-eap")
        native = ["", "", ""]
        if ok:
            # One probe per job containing any mesh interface. Count direct
            # iw joins/freq only for the corresponding fresh-state wdev trials.
            probe = int(any(v["config"]["mode"] == "mesh" for v in row["input"]["interfaces"].values()))
            joins = sum(len(r["expected"]["commands"]) for r in direct if r["name"] == name)
            native = [probe, joins, len(calls)-local]
        writer.writerow([name, "match" if ok else "closed", 1, iw, mac, wdev, mesh, local,
                         len(calls)-local, len(expected["files"]), *native])


def compare(temp, cases, out):
    # Discovery is outside the measurement. Feed both releases exactly the
    # same dump, leave merge_attrs and all projection code unchanged.
    d = temp/"handlers"
    d.mkdir()
    shutil.copyfile(cases/"dump.json", d/"dump.json")
    script = d/"mac80211.sh"
    script.write_text("#!/bin/sh\nexec cat dump.json\n")
    script.chmod(0o755)
    before, after = compile_example(temp, True), compile_example(temp, False)
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow("pair arm case iterations wall_ns allocs reallocs requested_B cpu_ns bytes sha256".split())
    for name in ("floor", "single", "dense"):
        witness = None
        observed = {"A": [], "B": []}
        n = 1_000_000 if name == "floor" else 4096
        for index, key in enumerate("ABBA"*4):
            rows = subprocess.check_output([before if key == "A" else after, d, name, str(n)],
                                           cwd=temp, text=True).splitlines()
            fields, cpu, payload = rows
            if witness is None:
                witness = payload
            assert payload == witness and fields.startswith(f"{name},{n},")
            writer.writerow([index//2, key, *fields.split(","), cpu, len(payload),
                             hashlib.sha256(payload.encode()).hexdigest()])
            out.flush()
            observed[key].append(float(cpu))
        for key, times in observed.items():
            noise = [abs(a/b - 1) for a, b in zip(times[::2], times[1::2]) if b > 0]
            print(name, key, "CPU ns", statistics.median(times),
                  "same-code pair noise %", round(100*statistics.median(noise), 2))


def floor(root, qemu, out):
    # Keep launch/emulation overhead explicit. This is NOT a speed ratio
    # between native and ucode. There is deliberately no emulator subtraction.
    check_pins(root)
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow("case n wall_us child_cpu_us".split())
    for case in ["empty", "schema"] * 8:
        code = ("exit(0);" if case == "empty" else
                "import * as fs from 'fs'; let v=json(fs.readfile('/usr/share/schema/wireless.wifi-iface.json'));"
                "if (!v.properties) exit(1);")
        start = resource.getrusage(resource.RUSAGE_CHILDREN)
        wall = time.monotonic_ns()
        subprocess.run([qemu, "-L", root, root/"usr/bin/ucode", "-e", code],
                       check=True, timeout=30, stdout=subprocess.DEVNULL)
        elapsed = (time.monotonic_ns()-wall)/1_000
        end = resource.getrusage(resource.RUSAGE_CHILDREN)
        writer.writerow([case, 1, round(elapsed, 2), round(1e6*(
            end.ru_utime+end.ru_stime-start.ru_utime-start.ru_stime), 2)])


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("release", type=Path)
    p.add_argument("cases", type=Path)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--qemu", default="qemu-aarch64")
    args = p.parse_args()
    assert not os.environ.get("CARGO_BUILD_TARGET"), "host toolchain only"
    args.out.mkdir()
    with tempfile.TemporaryDirectory(prefix="wifi-profile-") as directory:
        with (args.out/"effects.csv").open("x") as f:
            effects(args.cases, f)
        with (args.out/"launch.csv").open("x") as f:
            floor(args.release.resolve(), args.qemu, f)
        with (args.out/"projection.csv").open("x") as f:
            compare(Path(directory), args.cases, f)
