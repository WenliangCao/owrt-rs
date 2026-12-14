"""Pinned local inputs and reproducible builds. No network or device actions."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
sys.path.insert(0, str(PROJECT / "tools/validation"))
from images import reference
from apk_profile import digest, require

TRIPLE = "aarch64-unknown-linux-musl"
SOURCE = "fwtool-2025.10.03~04cd252e.tar.zst"
PINS = {
    SOURCE: "d0c72a6326aa5a5ee8360b0727075643aec63febc4849ab8f13aed315115d7ab",
    "v041.bin": "e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38",
    "stock.bin": "286dbbaf16588c22daeaf6dbc8ca02573a1c30fbeb8592e3ba58b865c8726043",
    "v041/usr/bin/fwtool": "0b19ce993e83eedcac5a9d742302d717e2aec99fc3055f64cadcd6a3ffa53397",
}


def run(args, **kw):
    return sp.run(args, check=True, **kw)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def save(path, data):
    path.write_text(json.dumps(data, sort_keys=True, indent=2) + "\n")


def env_path(name):
    return Path(os.environ[name]).resolve(strict=True)


def rust_build(repo, dest, link=(), target=False, crate="fwtool"):
    """Build into the repository's normal Cargo paths, copy only the ELF."""
    component = repo / "components" / crate
    env = {k: v for k, v in os.environ.items() if k not in (
        "CARGO_BUILD_TARGET", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUSTFLAGS")}
    require("CARGO_TARGET_DIR" not in env, "do not override Cargo target directories")
    binary = "fwtool" if crate == "fwtool" else "uci-rs"
    cmd = ["sh", PROJECT / "tools/cargo.sh", "rustc", "--release", "--locked",
           "--offline", "--manifest-path", component / "Cargo.toml", "--bin", binary]
    path = component / "target"
    if target:
        path /= TRIPLE
        cmd.extend(["--target", TRIPLE])
        sdk = env_path("SDK")
        cc, = sdk.glob("toolchain-*/bin/aarch64-openwrt-linux-musl-gcc")
        env["STAGING_DIR"] = str(sdk)
        env["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER"] = str(cc)
        cargo = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
        env["RUSTFLAGS"] = (
            f"-Dwarnings --remap-path-prefix={repo}=/build --remap-path-prefix={cargo}=/cargo "
            "-Clink-arg=-fuse-ld=bfd -Clink-arg=-Wl,-z,max-page-size=4096 "
            "-Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro -Clink-arg=-Wl,-z,pack-relative-relocs")
    if link:
        cmd.extend(["--", *(f"-Clink-arg={option}" for option in link)])
    run(cmd, env=env)
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(path / "release" / binary, dest)


def setup(work):
    require("huacnlee/cargo" in sp.check_output(["cargo", "-V"], text=True), "wrong Cargo")
    inputs, sources = env_path("INPUTS"), env_path("VERSIONS")
    for name, pin in PINS.items():
        path = (sources if name == SOURCE else inputs) / name
        require(digest(path) == pin, "unexpected " + name)
    reference(inputs / "v041")
    work.mkdir(parents=True)
    oracle = work / "control"
    oracle.mkdir()
    run(["tar", "-xf", sources / SOURCE, "--strip-components=1", "-C", oracle])
    host_c = work / "c/fwtool"
    host_c.parent.mkdir()
    run(["cc", "-O2", "-Wall", "-Wextra", "-Wno-unused-parameter",
         "-Werror", oracle / "fwtool.c", "-o", host_c])
    rust_build(PROJECT, work / "rust/fwtool")
    rust_build(PROJECT, work / "arm/fwtool", target=True)
    return {str(p.relative_to(work)): {"bytes": p.stat().st_size, "sha256": digest(p)}
            for p in (host_c, work / "rust/fwtool", work / "arm/fwtool")}


def commands(work):
    qemu = env_path("QEMU")
    stock = env_path("INPUTS") / "v041"
    return {
        "host": ([work / "c/fwtool"], [work / "rust/fwtool"]),
        "aarch64": ([qemu, "-L", stock, stock / "usr/bin/fwtool"], [qemu, work / "arm/fwtool"])
    }


if __name__ == "__main__":
    print(json.dumps(setup(Path(sys.argv[1]).resolve()), indent=2))
