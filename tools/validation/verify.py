#!/usr/bin/env python3
"""Build and verify in disposable host/SDK roots. No SSH, network or deployment."""
import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess as sp
import tempfile

from build import PROJECT, binaries
from differential import differential
from images import BASE, images, reference
from measure import measure


def path(value):
    return Path(value).resolve(strict=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=path, required=True, help="published v0.4.1 extracted root")
    parser.add_argument("--sources", type=path, required=True, help="pinned OpenWrt source archives")
    parser.add_argument("--sdk", type=path, required=True, help="Filogic SDK staging_dir")
    parser.add_argument("--host", type=path, help="SDK staging_dir/host (defaults to --sdk/host)")
    parser.add_argument("--qemu", type=path, required=True, help="qemu-aarch64")
    parser.add_argument("--out", type=Path, required=True, help="new directory outside checkout")
    parser.add_argument("--packages", action="store_true", help="keep the verified local fallback APK")
    opt = parser.parse_args()
    if not __debug__:
        parser.error("checks require Python without -O")
    out = opt.out.resolve()
    if any(out.is_relative_to(p) for p in (opt.root, PROJECT)) or out.exists():
        parser.error("--out must be a new directory outside the release and checkout")
    os.environ["LC_ALL"] = "C"
    before = reference(opt.root)
    with tempfile.TemporaryDirectory(prefix="val-") as tmp:
        work = Path(tmp)
        binaries(work, opt.sources, opt.sdk, BASE)
        report = {"base": BASE, "host": platform.machine(),
                  "cc": sp.check_output(["cc", "-dumpfullversion"], text=True).strip(),
                  "cargo": sp.check_output(["cargo", "-V"], text=True).strip(),
                  "rustc": sp.check_output([os.environ.get("RUSTC", "rustc"), "-V"], text=True).strip(),
                  "qemu": sp.check_output([opt.qemu, "--version"], text=True).splitlines()[0]}
        report["differential"] = differential(work, opt.root, opt.qemu)
        report["images"] = images(work, opt.root, opt.host or opt.sdk / "host", opt.qemu, before)
        report["host_costs"] = measure(work, opt.root)
        out.mkdir(parents=True)
        if opt.packages:
            for package in (work / "apk-fallback").glob("*.apk"):
                shutil.copy2(package, out)
        (out / "report.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
        print(f"local report: {out / 'report.json'}")


if __name__ == "__main__":
    main()
