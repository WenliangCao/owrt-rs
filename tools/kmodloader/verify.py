#!/usr/bin/env python3
"""One complete offline run. Guest input hashes and published-root inventory
are fixed; emulator paths are supplied by the operator. No deployment."""
import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess as sp
import tempfile

import guest
from lab import BASE, PROJECT, setup
from bench import benchmark
from images import reference
from profiles import profiles
from probes import bounded, layout, mutations, trace
from audit import inventory
from dispatch import siblings
from replay import check


def path(value):
    return Path(value).resolve(strict=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("root", "sources", "sdk", "qemu", "qemu-system", "kernel", "guest-root"):
        parser.add_argument("--" + key, type=path, required=True)
    parser.add_argument("--host", type=path, help="SDK staging_dir/host")
    parser.add_argument("--keep-fallback", action="store_true", help="keep the unsigned offline APK pair")
    parser.add_argument("--out", type=Path, required=True)
    opt = parser.parse_args()
    out = opt.out.resolve()
    if not __debug__ or out.exists() or any(out.is_relative_to(p) for p in (opt.root, PROJECT)):
        parser.error("require Python checks and a new output directory outside both trees")
    os.environ["LC_ALL"] = "C"
    before = reference(opt.root)
    report = {"base": BASE, "host": platform.machine(),
              "cc": sp.check_output(["cc", "-dumpfullversion"], text=True).strip(),
              "cargo": sp.check_output(["cargo", "-V"], text=True).strip(),
              "rustc": sp.check_output([os.environ.get("RUSTC", "rustc"), "-V"], text=True).strip(),
              "qemu": sp.check_output([opt.qemu, "--version"], text=True).splitlines()[0],
              "qemu-system": sp.check_output([opt.qemu_system, "--version"], env=guest.qemu_env(),
                                             text=True).splitlines()[0]}
    with tempfile.TemporaryDirectory(prefix="kmod-") as tmp:
        work = Path(tmp) / "stage"
        setup(work, opt.sources, opt.sdk)
        report["release_inputs"] = inventory(opt.root)
        report["release_elf"] = {
            f.name: {"bytes": f.stat().st_size, "sha256": guest.digest(f)}
            for f in (work / "release").iterdir()
        }
        report["differential"] = check(work, opt.root, opt.qemu)
        report["negative_each"] = bounded(work, opt.root, opt.qemu)
        report["syscalls"] = trace(work, opt.root, opt.qemu)
        report["mutations"] = mutations(work, opt.root, opt.qemu)
        report["images"] = profiles(work, opt.root, opt.host or opt.sdk / "host", opt.qemu, before)
        report["siblings"] = siblings(opt.root, opt.qemu, work / "baseline-unpacked/sbin/uci",
                                      work / "fallback-unpacked/sbin/kmodloader")
        report["guest"] = {}
        for profile in ("baseline", "fallback", "standalone"):
            binary = work / (profile + "-unpacked") / "sbin/kmodloader"
            report["guest"][profile] = guest.run(opt.qemu_system, opt.kernel, opt.guest_root, binary)
        report["host_costs"] = benchmark(work, opt.root)
        report["inline_memory"] = layout(work, opt.root)
        out.mkdir(parents=True)
        if opt.keep_fallback:
            for package in (work / "apk-fallback").glob("*.apk"):
                shutil.copy2(package, out)
        (out / "report.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
    print("verified report:", out / "report.json")


if __name__ == "__main__":
    main()
