#!/usr/bin/env python3
"""Build standalone, size-optimised and shared-ELF *controls* on Linux CI."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess as sp

REPO = Path(__file__).resolve().parents[2]
TARGET = "aarch64-unknown-linux-musl"


def compile_set(staging, output, controls):
    toolchain, = staging.glob("toolchain-aarch64*")
    cc = toolchain / "bin/aarch64-openwrt-linux-musl-gcc"
    if not cc.is_file():
        raise ValueError(f"no Filogic compiler in {staging}")
    cargo_home = Path(os.environ.get("CARGO_HOME", "~/.cargo")).expanduser().resolve()
    output.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, STAGING_DIR=str(staging), CARGO_BUILD_TARGET=TARGET,
               CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=str(cc),
               CARGO_PROFILE_RELEASE_PANIC="abort")

    def build(root, name, crate, level):
        flags = (f"-Dwarnings --remap-path-prefix={root}=/build "
                 f"--remap-path-prefix={cargo_home}=/cargo -Ctarget-cpu=cortex-a53 "
                 "-Ctarget-feature=+crt-static -Clink-arg=-fuse-ld=bfd "
                 "-Clink-arg=-Wl,-z,max-page-size=4096 -Clink-arg=-Wl,-z,now "
                 "-Clink-arg=-Wl,-z,relro -Clink-arg=-Wl,-z,pack-relative-relocs")
        sp.run(["sh", REPO / "tools/cargo.sh", "build", "--release", "--locked",
                "--manifest-path", f"components/{crate}/Cargo.toml"],
               cwd=root, env=dict(env, RUSTFLAGS=flags, CARGO_PROFILE_RELEASE_OPT_LEVEL=level),
               check=True)
        elf = root / "components" / crate / "target" / TARGET / "release" / (crate + "-rs")
        shutil.copy2(elf, output / name)
        print(f"{name}: {elf.stat().st_size} B", flush=True)

    def fresh(work, name):
        copy = work / name
        for crate in ("platform", "ubus", "uci", "procd", "ujail"):
            folder = Path("components") / crate
            shutil.copytree(REPO / folder, copy / folder, ignore=shutil.ignore_patterns("target"))
        return copy

    # Cargo fingerprints of path dependencies can vary with the absolute
    # source directory even when rustc remaps paths. Use a single private
    # scratch root as in ADR 0018, never a shared target or existing tree.
    work = Path("/tmp/owrt-ujail-profiles")
    work.mkdir(mode=0o700)
    try:
        if controls:
            for level in ("s", "z"):
                build(fresh(work, level), f"opt-{level}", "ujail", level)
            root = fresh(work, "alone")
            build(root, "procd", "procd", "3")
            root = fresh(work, "shared")
            path = root / "components/procd"
            cargo = path / "Cargo.toml"
            text = cargo.read_text()
            cargo.write_text(text.replace("[dependencies]\n", "[dependencies]\n"
                             'owrt-ujail = { path = "../ujail" }\n'))
            main = path / "platform/entry.rs"
            source = main.read_text()
            main.write_text(source.replace("fn main() {", """mod isolate;
fn main() {
    if std::env::args_os().next().as_deref() == Some(std::ffi::OsStr::new("/sbin/ujail")) {
        return isolate::main();
    }
"""))
            entry = (root / "components/ujail/platform/entry.rs").read_text()
            (main.parent / "isolate.rs").write_text(entry.replace("fn main()", "pub fn main()"))
            sp.run(["sh", REPO / "tools/cargo.sh", "generate-lockfile", "--offline",
                    "--manifest-path", cargo], cwd=root, env=env, check=True)
            build(root, "shared", "procd", "3")
        build(fresh(work, "native"), "native", "ujail", "3")
    finally:
        shutil.rmtree(work)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--staging", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--controls", action="store_true")
    args = p.parse_args()
    compile_set(args.staging.resolve(), args.output.resolve(), args.controls)
