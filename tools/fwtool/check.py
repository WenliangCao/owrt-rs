#!/usr/bin/env python3
"""All offline checks. Export the pinned tools/inputs described in the README."""
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile

import audit
import bench
import guest
from lab import PINS, PROJECT, TRIPLE, env_path, require, run, save, setup
from profiles import profiles
from replay import replay
from screen import prototypes


def tests():
    sdk = env_path("SDK")
    linker, = sdk.glob("toolchain-*/bin/aarch64-openwrt-linux-musl-gcc")
    manifest = PROJECT / "components/fwtool/Cargo.toml"
    cargo = ["sh", PROJECT / "tools/cargo.sh"]
    env = dict(os.environ, STAGING_DIR=str(sdk),
               CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER=str(env_path("QEMU")),
               CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=str(linker))
    run([*cargo, "fmt", "--manifest-path", manifest, "--check"])
    args = ["--manifest-path", manifest, "--locked", "--offline"]
    run([*cargo, "clippy", *args, "--all-targets", "--", "-D", "warnings"], env=env)
    run([*cargo, "test", *args, "--tests"], env=env)
    run([*cargo, "test", *args, "--lib", "--target", TRIPLE], env=env)


def all_checks(out):
    os.umask(0o022)
    os.environ["LC_ALL"] = "C"
    os.environ.setdefault("CARGO_BUILD_JOBS", "1")
    require("CARGO_TARGET_DIR" not in os.environ, "no target overrides")
    require(not out.is_relative_to(PROJECT), "keep lab outputs outside checkout")
    compiler = sp.check_output([os.environ.get("RUSTC", "rustc"), "-V"], text=True).strip()
    require(compiler.startswith("rustc 1.100.1 "), "unexpected compiler")
    out.mkdir(parents=True)
    tests()
    with tempfile.TemporaryDirectory(prefix="fwtool-") as directory:
        fresh = Path(directory)
        work = fresh / "build"
        builds = setup(work)
        save(out / "inventory.json", audit.inventory())
        compatibility = replay(work)
        save(out / "compatibility.json", {"inputs": PINS, "compiler": compiler,
                                        "builds": builds, "replay": compatibility})
        save(out / "prototypes.json", prototypes(work))
        stage = fresh / "profiles"
        save(out / "layouts.json", profiles(work, stage))
        save(out / "guest.json", guest.guest(stage))
        report = bench.benchmark(work, fresh / "measure")
        raw = report.pop("rows_cpu_us_wall_ns_wait4_maxrss_kib")
        (out / "raw.json").write_text(json.dumps(raw, separators=(",", ":")) + "\n")
        save(out / "measurements.json", report)
    print("All checks passed; no physical device or production image was changed.")


if __name__ == "__main__":
    all_checks(Path(sys.argv[1]).resolve())
