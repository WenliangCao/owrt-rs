#!/usr/bin/env python3
"""Build a release and comparison-only layouts. No privileged operations."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
TARGET = "aarch64-unknown-linux-musl"
CC = Path(os.environ["CC_arm"])
WRAPPED = ["malloc", "calloc", "realloc", "posix_memalign", "strdup", "strndup", "asprintf"]
SOURCES = {"fstools-2026.05.23~16718b6e.tar.zst":
           "c266c906cc40b0422f1e74e0118f68bb123c04233dfbf4689847eba74abec4eb",
           "libubox-2026.06.19~7dd12784.tar.zst":
           "82f1a83069c0636722fc1c57d567a21f8b14d14904c8bf10059d2a467edd2a10"}


def one(path, old, new):
    content = path.read_text()
    if content.count(old) != 1:
        raise ValueError(f"source boundary changed: {path} {old}")
    path.write_text(content.replace(old, new))


def environment(repo):
    if "CARGO_TARGET_DIR" in os.environ or "CARGO_ENCODED_RUSTFLAGS" in os.environ:
        raise ValueError("use the pinned independent Cargo targets")
    cache = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
    flags = (f"-Dwarnings --remap-path-prefix={repo}=/build --remap-path-prefix={cache}=/cargo "
             "-Clink-arg=-fuse-ld=bfd -Clink-arg=-Wl,-z,max-page-size=4096 "
             "-Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro -Clink-arg=-Wl,-z,pack-relative-relocs")
    return dict(os.environ, RUSTFLAGS=flags, CARGO_BUILD_JOBS="1", CARGO_INCREMENTAL="0",
                CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=str(CC))


def rust(repo, dest, binary="fstools-rs", component="fstools", link=()):
    base = repo / "components" / component
    cmd = ["sh", PROJECT / "tools/cargo.sh", "rustc", "--offline", "--release", "--locked",
           "--target", TARGET, "--manifest-path", base / "Cargo.toml", "--bin", binary]
    if link:
        cmd.extend(["--", *("-Clink-arg=" + s for s in link)])
    sp.run(cmd, check=True, env=environment(repo))
    shutil.copy2(base / "target" / TARGET / "release" / binary, dest)


def copy(repo, names):
    for name in names:
        src = PROJECT / "components" / name
        shutil.copytree(src, repo / "components" / name, ignore=shutil.ignore_patterns("target"))


def variants(repo, out):
    """All changes here are private comparison fixtures, never installed."""
    copy(repo, ["fstools", "platform", "uci"])
    main = repo / "components/fstools/src/main.rs"
    # Two independent process images, one constant entry at link time.
    one(main, "owrt_fstools::run(&bytes)", "owrt_fstools::mount_only(&bytes)")
    library = main.parent / "lib.rs"
    with library.open("a") as source:
        source.write('\npub fn mount_only(args: &[&[u8]]) -> u8 { '
                     'match mount_root(&args[1..]) { Ok(()) => 0, '
                     'Err(e) => { log(format_args!("fstools: {e}")); 255 } } }\n')
    rust(repo, out / "mount_root")
    shutil.copyfile(PROJECT / "components/fstools/src/main.rs", main)
    one(library, "return mount_root(args);", 'return Err(invalid("unexpected applet"));')
    rust(repo, out / "factoryreset")
    shutil.copyfile(PROJECT / "components/fstools/src/lib.rs", library)
    # Equal flags, source tree and default features; only the additional
    # basename dispatch and dependency vary between these two UCI builds.
    uci = repo / "components/uci"
    rust(repo, out / "uci", "uci-rs", "uci")
    one(uci / "Cargo.toml", "[dependencies]", '[dependencies]\nowrt-fstools = { path = "../fstools" }')
    one(uci / "platform/entry.rs", '    #[cfg(feature = "kmodloader")]',
        '    if args.clone().next().is_some_and(owrt_fstools::is_applet) {\n'
        '        return i32::from(owrt_fstools::run(&args.collect::<Vec<_>>()));\n'
        '    }\n    #[cfg(feature = "kmodloader")]')
    sp.run(["sh", PROJECT / "tools/cargo.sh", "generate-lockfile", "--offline",
            "--manifest-path", uci / "Cargo.toml"], env=environment(repo), check=True)
    rust(repo, out / "shared", "uci-rs", "uci")


def counters(work, out):
    meter = work / "counter.o"
    sp.run([CC, "-Os", "-ffunction-sections", "-fPIC", "-c", PROJECT / "tools/ujail/counter.c", "-o", meter], check=True)
    link = [str(meter), *(f"-Wl,--wrap={s}" for s in WRAPPED)]
    rust(PROJECT, out / "meter-rust", link=[*link, "-lc"])
    for name, sha in SOURCES.items():
        archive = Path(os.environ["VERSIONS"]) / name
        if hashlib.sha256(archive.read_bytes()).hexdigest() != sha:
            raise ValueError("unrecognized upstream: " + name)
        dest = work / name.split("-")[0]
        dest.mkdir()
        sp.run(["tar", "--zstd", "-xf", archive, "--strip-components=1", "-C", dest], check=True)
    # As in tools/ujail/count.py: target DSOs have no section table.
    # This link-only provider is never passed to QEMU. The actual tests
    # resolve its SONAME against the original published library.
    ubox = work / "libubox.so.20260213"
    sp.run([CC, "-Os", "-fPIC", "-shared", "-I", work, "-Wl,-soname," + ubox.name,
            "ulog.c", "utils.c", "md5.c", "-o", ubox], cwd=work / "libubox", check=True)
    fs = work / "fstools"
    for applet in ["mount_root", "factoryreset"]:
        sp.run([CC, "-Os", "-ffunction-sections", "-fdata-sections", "-I", work,
                fs / (applet + ".c"), *sorted((fs / "libfstools").glob("*.c")),
                ubox, "-Wl,--allow-shlib-undefined", "-Wl,--gc-sections",
                *link, "-o", out / ("meter-" + applet)], check=True)
        dynamic = sp.check_output(["readelf", "-dW", out / ("meter-" + applet)], text=True)
        if f"[{ubox.name}]" not in dynamic or "[libfstools.so]" in dynamic:
            raise ValueError("unexpected counter linkage")


def main(out):
    out.mkdir(exist_ok=True)
    sp.run([CC, "-Os", "-Wall", "-Wextra", "-Werror", HERE / "measure.c",
            "-o", out / "measure"], check=True)
    rust(PROJECT, out / "fstools-rs")
    with tempfile.TemporaryDirectory() as d:
        work = Path(d)
        counters(work, out)
        variants(work / "trial", out)
    print(json.dumps({p.name: {"sha256": hashlib.sha256(p.read_bytes()).hexdigest(),
                               "bytes": p.stat().st_size} for p in out.iterdir() if p.is_file()},
                     sort_keys=True))


if __name__ == "__main__":
    main(Path(sys.argv[1]).absolute())
