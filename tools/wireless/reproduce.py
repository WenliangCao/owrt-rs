#!/usr/bin/env python3
"""Offline end-to-end harness: writes a new evidence directory, never starts a service."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

from check import HERE, REPO, check_pins


def run(args):
    env = dict(os.environ, CARGO_NET_OFFLINE="true")
    env.pop("CARGO_BUILD_TARGET", None)
    if env.get("PYTHONOPTIMIZE") or not __debug__:
        raise SystemExit("Assertions are part of these experiments; run without -O.")
    for key in ("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER", "QEMU_LD_PREFIX"):
        if not env.get(key):
            raise SystemExit("Missing SDK setting: " + key)
    env["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER"] = args.qemu
    def trial(name, *argv):
        print(f"== {name} ==", flush=True)
        subprocess.run([sys.executable, "-B", HERE/name, *argv], env=env, check=True, cwd=REPO)
    root = args.release.resolve()
    check_pins(root)
    out = args.out.resolve()
    out.mkdir(mode=0o700)
    artifacts = out/"data"
    artifacts.mkdir()
    cases, matrix = out/"cases", out/"matrix"
    trial("dependencies.py", root, "--apk", args.apk.resolve(), "--out", out/"deps")
    trial("build.py", root, "--work", args.work.resolve(), "--mksq", args.mksq.resolve(), "--out", matrix)
    trial("check.py", root, "--qemu", args.qemu, "--out", cases, "--sdk", "--projected",
          "--matrix", matrix, "--apk", args.apk.resolve())
    trial("trace.py", root, cases, "--qemu", args.qemu, "--out", artifacts/"trace.csv")
    trial("sweep.py", root, cases, "--qemu", args.qemu, "--sdk", "--out", artifacts/"sweep.csv")
    trial("receipts.py", root, cases, "--out", artifacts)
    trial("native_trace.py", root, cases, "--out", artifacts/"native.csv")
    trial("bench.py", root, cases, "--qemu", args.qemu, "--out", out/"projection")
    for group in ("deps", "matrix", "projection"):
        for path in (out/group).glob("*.csv"):
            shutil.copyfile(path, artifacts/path.name)
    for batch, name in [(1, "handler.csv"), (8, "handler-he.csv")]:
        trial("handler.py", root, cases, "--archive", args.archive.resolve(), "--batch", str(batch),
              "--include", args.include.resolve(), "--out", artifacts/name)
    trial("summary.py", artifacts)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("release", type=Path, help="unmodified, extracted v0.4.1 userspace")
    p.add_argument("--out", type=Path, required=True, help="new directory (parent must exist)")
    p.add_argument("--apk", type=Path, required=True)
    p.add_argument("--mksq", type=Path, required=True)
    p.add_argument("--archive", type=Path, required=True, help="pinned ucode source tar.zst")
    p.add_argument("--include", type=Path, default=Path("/usr/include"), help="json-c include root")
    p.add_argument("--qemu", default=os.environ.get("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER",
                                                  "qemu-aarch64"))
    p.add_argument("--work", type=Path, default=Path("/tmp/owrt-wireless-final"),
                   help="fixed new private SDK slot, outside the output directory")
    args = p.parse_args()
    args.qemu = shutil.which(args.qemu)
    if args.qemu is None:
        p.error("qemu-aarch64 not found")
    run(args)
