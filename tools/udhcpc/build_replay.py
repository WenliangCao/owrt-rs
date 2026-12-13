"""Copy unmodified production code except the Linux adapter into a throwaway replay build."""

import os
from pathlib import Path
import shutil
import subprocess as sp
import sys

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]


def build(out, *, meter=None):
    out.mkdir()
    for package in ("platform", "udhcpc"):
        shutil.copytree(REPO / "components" / package, out / package,
                        ignore=shutil.ignore_patterns("target"))
    shutil.copyfile(HERE / "replay.rs", out / "udhcpc/src/system.rs")
    env = os.environ.copy()
    # Only the offline replay leaves the RX header validator unused.
    env["RUSTFLAGS"] = env.get("RUSTFLAGS", "") + " -Adead_code"
    if meter:
        env["RUSTFLAGS"] += "".join(" -Clink-arg=" + part for part in meter.split())
    sp.run([REPO / "tools/cargo.sh", "build", "--release", "--locked",
            "--manifest-path", out / "udhcpc/Cargo.toml"], cwd=REPO, env=env, check=True)
    return out / "udhcpc/target" / env.get("CARGO_BUILD_TARGET", "") / "release/udhcpc-rs"


if __name__ == "__main__":
    print(build(Path(sys.argv[1]).resolve()))
