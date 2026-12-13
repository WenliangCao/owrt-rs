#!/usr/bin/env python3
"""Build and compare both offline clients; optional SDK/QEMU and host measurement."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess as sp

import bench
import build_oracle
import build_replay
import differential


def qemu_runner(toolchain):
    # Replays clear the environment; resolve even a non-system emulator now.
    exe = shutil.which("qemu-aarch64")
    if not exe:
        raise ValueError("qemu-aarch64 is required with --sdk")
    return [str(Path(exe).absolute()), "-L", str(toolchain)]


def compare(out, name, c, rust, runner=()):
    result = differential.run([*runner, c], [*runner, rust])
    print(name, result, flush=True)
    (out / f"{name}.json").write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("busybox", type=Path)
    parser.add_argument("openwrt", type=Path)
    parser.add_argument("out", type=Path, help="fresh, empty scratch directory to create")
    parser.add_argument("--sdk", type=Path, help="extracted 25.12.6 Filogic SDK root")
    parser.add_argument("--bench", action="store_true", help="run control pairs and separate allocation probes")
    args = parser.parse_args()
    if any(v in os.environ for v in ("CARGO_BUILD_TARGET", "CARGO_TARGET_DIR")):
        parser.error("start from a host shell without target overrides")
    bb, ow, out = (p.resolve() for p in (args.busybox, args.openwrt, args.out))
    out.mkdir()
    for cmd in (["cc", "--version"], ["cargo", "-V"], ["rustc", "-V"]):
        print(sp.check_output(cmd, text=True).splitlines()[0], flush=True)
    c = build_oracle.build(bb, ow, out / "host-c")
    rust = build_replay.build(out / "host-rust")
    host = compare(out, "host", c, rust)
    if args.bench:
        flags = bench.flags(out)
        cm = build_oracle.build(bb, ow, out / "meter-c", meter=flags)
        rm = build_replay.build(out / "meter-rust", meter=flags)
        results = bench.run(c, rust, cm, rm)
        (out / "bench.json").write_text(json.dumps(results, indent=2, sort_keys=True) + "\n")
        print("bench", {k: v["direction"] for k, v in results["timings"].items()}, flush=True)
    if args.sdk:
        staging = args.sdk.resolve() / "staging_dir"
        toolchain, = staging.glob("toolchain-aarch64_cortex-a53*_musl")
        cross = str(toolchain / "bin/aarch64-openwrt-linux-musl-")
        os.environ.update(STAGING_DIR=str(staging),
                          CARGO_BUILD_TARGET="aarch64-unknown-linux-musl",
                          CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=cross+"gcc")
        c = build_oracle.build(bb, ow, out / "sdk-c", cross=cross)
        rust = build_replay.build(out / "sdk-rust")
        sdk = compare(out, "sdk", c, rust, qemu_runner(toolchain))
        if host != sdk:
            raise ValueError("host and SDK records differ; inspect both before approval")


if __name__ == "__main__":
    main()
