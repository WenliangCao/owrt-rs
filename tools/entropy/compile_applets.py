"""Verified inputs, static SDK builds, no device or host RNG execution."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess as sp
import tempfile

from guest import HERE, REPO, require

TARGET = "aarch64-unknown-linux-musl"
CRATE = REPO / "components/entropy"
BINS = CRATE / "platform"
WORK = Path("/tmp/owrt-entropy-profiles")
JENT = "urngd-2025.10.03~f17e33d9"
UBOX = "ubox-2025.10.30~6f78fa49"
SOURCES = {
    JENT + ".tar.zst": "7ca9e2e796b28df27b9b1ecd35987fe6e0ae2425e4ec92dff420386572dbbdc9",
    UBOX + ".tar.zst": "41c28d9152cdf2998a4d867827655548f823de9de522a113a45ed1efef97d3ae",
    "libubox-2026.06.19~7dd12784.tar.zst": "82f1a83069c0636722fc1c57d567a21f8b14d14904c8bf10059d2a467edd2a10",
    "linux-6.12.112.tar.xz": "164dc9d1f6c93c61a15e1f071c48379b467f2b17c469cce7223471968208ed03",
}


def run(args, **kw):
    return sp.run(args, check=True, **kw)


def member(folder, archive, path):
    return sp.check_output(["tar", "--zstd", "-xOf", folder / (archive + ".tar.zst"),
                            archive + "/" + path])


def upstream(folder):
    for name, digest in SOURCES.items():
        with (folder / name).open("rb") as f:
            require(hashlib.file_digest(f, "sha256").hexdigest() == digest, f"source drift: {name}")
    for name in ("jitterentropy-base-user.h", "jitterentropy.h", "jitterentropy-base.c"):
        original = member(folder, JENT, "3rdparty/jitterentropy-rngd/" + name)
        lines = [line.rstrip(b" \t") for line in original.splitlines()]
        if name == "jitterentropy.h":
            lines[158] = b"\t\t\t\t       " + lines[158].lstrip()
        candidate = b"\n".join(lines) + b"\n"
        if name == "jitterentropy-base.c":
            before = b"out:\n\tif (enable_notime)"
            require(candidate.count(before) == 1, "unexpected placement of startup test")
            candidate = candidate.replace(before, b"out:\n"
                b"\t/* OpenWrt-RS: also reject a sticky failure in the last partial window. */\n"
                b"\tif (!ret && ec.health_failure)\n\t\tret = EHEALTH;\n\tif (enable_notime)")
        require(candidate == (BINS / "vendor" / name).read_bytes(), "unapproved core change: " + name)


def compiler(staging, user):
    cc, = staging.glob("toolchain-aarch64*/bin/aarch64-openwrt-linux-musl-gcc")
    require("huacnlee/cargo" in sp.check_output(["cargo", "-V"], text=True), "wrong cargo")
    cargo_home = Path(os.environ.get("CARGO_HOME", "~/.cargo")).expanduser().resolve()
    flags = (f"-Dwarnings --remap-path-prefix={WORK}=/build "
             f"--remap-path-prefix={cargo_home}=/cargo -Ctarget-cpu=cortex-a53 "
             "-Ctarget-feature=+crt-static -Clink-arg=-fuse-ld=bfd "
             "-Clink-arg=-Wl,-z,max-page-size=4096 -Clink-arg=-Wl,-z,now "
             "-Clink-arg=-Wl,-z,relro -Clink-arg=-Wl,-z,pack-relative-relocs")
    os.environ.update(CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=str(cc),
                      CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER=str(user),
                      CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUSTFLAGS=flags,
                      CARGO_INCREMENTAL="0", CARGO_NET_OFFLINE="true", CARGO_BUILD_JOBS="1",
                      STAGING_DIR=str(staging), CI="true")
    return cc


def cargo(action, crate, *extra):
    manifest = f"components/{crate}/Cargo.toml"
    run(["sh", REPO / "tools/cargo.sh", action, "--locked", "--manifest-path", manifest, *extra], cwd=WORK)


def build(staging, user, folder_sources, out):
    out.mkdir(parents=True, exist_ok=False)
    upstream(folder_sources)
    # ADR 0018/#36: path dependencies can change Cargo fingerprints
    # despite remapping. Never reuse an existing scratch root or touch the
    # shared cache; occupy this one only during compilation.
    WORK.mkdir(mode=0o700)
    try:
        for name in ("entropy", "platform", "uci"):
            folder = Path("components") / name
            shutil.copytree(REPO / folder, WORK / folder, ignore=shutil.ignore_patterns("target"))
        for name in ("rust-toolchain.toml", "rustfmt.toml"):
            if (REPO / name).is_file():
                shutil.copyfile(REPO / name, WORK / name)
        compile_set(staging, user, folder=folder_sources, out=out)
    finally:
        shutil.rmtree(WORK)


def compile_set(staging, user, folder, out):
    cc = compiler(staging, user)
    common = ["-Wall", "-Wextra", "-Werror"]
    policy = ["-std=gnu99", "-O0", "-U_FORTIFY_SOURCE", "-fno-lto", "-fno-strict-aliasing",
              "-Wno-unused-parameter"]
    run(["cc", *common, *policy, HERE / "health.c", "-o", out / "health-host"])
    run([out / "health-host"])
    run([cc, *common, *policy, "-static", HERE / "health.c", "-o", out / "health-arm"])
    run([user, out / "health-arm"])
    # Negative control: an accidental optimized timing core must not build.
    bad = sp.run([cc, *policy, "-O2", "-c", BINS / "jitter.c", "-o", out / "bad.o"],
                 capture_output=True)
    require(bad.returncode and b"without optimization" in bad.stderr, "missing -O0 gate")
    run([cc, *common, "-Os", "-s", HERE / "probe.c", "-o", out / "probe"])
    run(["cargo", "fmt", "--manifest-path", CRATE / "Cargo.toml", "--check"])
    cargo("test", "entropy", "--all-features")
    cargo("clippy", "entropy", "--all-targets", "--all-features", "--", "-Dwarnings")
    common = ["--target", TARGET, "--release"]
    cargo("test", "entropy", "--lib", *common)
    for name, crate, flags in [("native", "entropy", []),
                               ("shared", "entropy", ["--features", "shared-uci"]),
                               ("uci", "uci", [])]:
        cargo("build", crate, *common, *flags)
        original = WORK / "components" / crate / "target" / TARGET / "release" / (crate + "-rs")
        shutil.copy2(original, out / name)
    # Separate instrumented executables, not the binaries whose time was measured.
    with tempfile.TemporaryDirectory() as work:
        counter = Path(work) / "counter.o"
        hooks = [f"-Wl,--wrap={fn}" for fn in
                 ("malloc", "calloc", "realloc", "posix_memalign", "strdup", "strndup", "asprintf")]
        run([cc, "-Os", "-fPIC", "-ffunction-sections", "-Wall", "-Wextra", "-Werror",
             "-c", HERE.parent / "ujail/counter.c", "-o", counter])
        command = Path(work) / "getrandom.c"
        command.write_bytes(member(folder, UBOX, "getrandom.c"))
        run([cc, "-Os", "-s", *hooks, command, counter, "-o", out / "count-c"])
        cargo("rustc", "entropy", "--bin", "entropy-rs", *common, "--",
              f"-Clink-arg={counter}", *["-Clink-arg=" + arg for arg in hooks], "-Clink-arg=-lc")
        shutil.copy2(WORK / "components/entropy/target" / TARGET / "release/entropy-rs", out / "count-r")
    # Leave cargo's conventional executable pointing to the production build.
    cargo("build", "entropy", *common)
