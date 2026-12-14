"""Build separate, non-installable oracle/recorder binaries and real ELFs."""
from contextlib import contextmanager
import hashlib
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
sys.path.insert(0, str(PROJECT / "tools/validation"))
from build import TARGET, run, unpack

BASE = "545fb9bab4b39e5c90b9c37329215b68ca81a27f"
APPLETS = ("kmodloader", "insmod", "lsmod", "rmmod", "modprobe", "modinfo")
FEATURES = "kmodloader,validation"


def links(out):
    for applet in APPLETS[1:]:
        if not (out / applet).is_symlink():
            (out / applet).symlink_to("kmodloader")


def c_build(work, cross):
    src = work / "src"
    code = (src / "ubox/kmodloader.c").read_text()
    if hashlib.sha256(code.encode()).hexdigest() != (
            "5a18248078ff16e358cabf0c217ca4bb71eeea66f7a8a7b0ec54ba43256a341c"):
        raise ValueError("unexpected upstream implementation")
    for old, new in (
            ('"/lib"', '"lib"'),
            ('"/proc/modules"', '"proc/modules"'),
            ('"/etc/modules.conf"', '"etc/modules.conf"'),
            ('"/etc/modules.d/"', '"etc/modules.d/"'),
            ('getenv("LD_LIBRARY_PATH")', 'getenv("FIXTURE_ROOTS")'),
            ('uname(&ver);', 'strcpy(ver.release, "6.12.112");'),
            ('syscall(__NR_init_module, data, (unsigned long) s.st_size, options)',
             'fixture_insert(data, s.st_size, options)'),
            ('syscall(__NR_delete_module, m->name, 0)', 'fixture_remove(m->name, 0)'),
            ('#include <libubox/list.h>', '#include <libubox/list.h>\n#include "fixture.c"')):
        if code.count(old) != 1:
            raise ValueError(f"unmatched fixture seam: {old}")
        code = code.replace(old, new)
    if "syscall(" in code:
        raise ValueError("unexpected kernel operation")
    (src / "record.c").write_text(code)
    meter = work / "meter.o"
    run(["cc", "-O2", "-fPIC", "-c", PROJECT / "tools/udhcpc/meter.c", "-o", meter])
    wrapped = [meter, "-Wl,--wrap=malloc,--wrap=calloc,--wrap=realloc"]
    for arch, cc, link in (("host", "cc", []), ("arm", cross, []), ("meter", "cc", wrapped)):
        out = work / arch / "c"
        out.mkdir(parents=True)
        run([cc, "-Os", "-ffunction-sections", "-fdata-sections", "-I.", "-I", HERE,
             "record.c", "libubox/avl.c", "libubox/avl-cmp.c", "libubox/kvlist.c",
             "libubox/utils.c", "-Wl,--gc-sections", *link, "-o", out / "kmodloader"], cwd=src)
        links(out)
    return wrapped


def build(repo, name, cross=None, features="", link=()):
    manifest = repo / "components/uci/Cargo.toml"
    env = {k: v for k, v in os.environ.items() if k not in (
        "CARGO_BUILD_TARGET", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS")}
    if "CARGO_TARGET_DIR" in env:
        raise ValueError("use repository target directories")
    binary = manifest.parent / "target"
    if cross:
        env["CARGO_BUILD_TARGET"] = TARGET
        env["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER"] = str(cross)
        cache = Path(env.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
        env["RUSTFLAGS"] = (
            f"-Dwarnings --remap-path-prefix={repo}=/build --remap-path-prefix={cache}=/cargo "
            "-Clink-arg=-fuse-ld=bfd -Clink-arg=-Wl,-z,max-page-size=4096 "
            "-Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro -Clink-arg=-Wl,-z,pack-relative-relocs")
        binary /= TARGET
    cmd = ["sh", PROJECT / "tools/cargo.sh", "rustc", "--offline", "--locked", "--release",
           "--manifest-path", manifest, "--bin", "uci-rs"]
    if features:
        cmd.extend(["--features", features])
    if link:
        cmd.extend(["--", *(f"-Clink-arg={option}" for option in link)])
    run(cmd, env=env)
    name.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(binary / "release/uci-rs", name)


@contextmanager
def checkout():
    # Cargo path hashing: use a fixed path and never adopt an existing tree.
    root = Path("/tmp/owrt-kmod-comparison-v1")
    root.mkdir(mode=0o700)
    try:
        yield root / "repo"
    finally:
        shutil.rmtree(root)


def staged(path):
    for name in ("uci", "platform"):
        rel = Path("components") / name
        shutil.copytree(PROJECT / rel, path / rel, ignore=shutil.ignore_patterns("target"))


def record(work, cross, wrapped):
    with checkout() as repo:
        staged(repo)
        shutil.copyfile(HERE / "fixture.rs", repo / "components/uci/src/kmod/system.rs")
        for arch, target, link in (("host", None, ()), ("arm", cross, ()), ("meter", None, wrapped)):
            out = work / arch / "rust"
            build(repo, out / "kmodloader", target, FEATURES, link)
            links(out)


def release(work, cross):
    out = work / "release"
    with checkout() as repo:
        repo.mkdir()
        archive = sp.check_output(["git", "-C", PROJECT, "archive", BASE,
                                   "components/uci", "components/platform"])
        run(["tar", "-xf", "-", "-C", repo], input=archive)
        build(repo, out / "baseline", cross)
        build(repo, out / "validation", cross, "validation")
    with checkout() as repo:
        staged(repo)
        build(repo, out / "kmodloader", cross, FEATURES)
        build(repo, out / "default", cross)
        # Size counterfactual only. Same startup ABI; no UCI fallback dispatch.
        entry = repo / "components/uci/platform/entry.rs"
        old = "owrt_uci::cli::run(args.map(<[u8]>::to_vec).collect())"
        if entry.read_text().count(old) != 1:
            raise ValueError("unexpected UCI dispatch")
        entry.write_text(entry.read_text().replace(old, "255"))
        build(repo, out / "standalone", cross, "kmodloader")


def setup(work, sources, sdk):
    work.mkdir(parents=True)
    cross, = sdk.glob("toolchain-*/bin/aarch64-openwrt-linux-musl-gcc")
    os.environ["STAGING_DIR"] = str(sdk)
    unpack(work, sources)
    wrapped = c_build(work, cross)
    record(work, cross, wrapped)
    release(work, cross)
