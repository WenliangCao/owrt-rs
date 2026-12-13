"""Reproducible, offline tools for the pinned OpenWrt and Rust inputs."""
from contextlib import contextmanager
import hashlib
import os
from pathlib import Path
import shutil
import subprocess as sp

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
TARGET = "aarch64-unknown-linux-musl"
SOURCE = {
    "ubox-2025.10.30~6f78fa49": "41c28d9152cdf2998a4d867827655548f823de9de522a113a45ed1efef97d3ae",
    "uci-2025.12.02~66127cd7": "ff23a9825aeac8da14a7142e985d598043c0287a463279f24863c580622bf18d",
    "libubox-2026.06.19~7dd12784": "82f1a83069c0636722fc1c57d567a21f8b14d14904c8bf10059d2a467edd2a10",
}


def run(args, **kw):
    sp.run(args, check=True, **kw)


def unpack(work, source):
    src = work / "src"
    for package, sha in SOURCE.items():
        path = source / f"{package}.tar.zst"
        if hashlib.sha256(path.read_bytes()).hexdigest() != sha:
            raise ValueError(f"source hash: {package}")
        out = src / package.split("-")[0]
        out.mkdir(parents=True)
        run(["tar", "--zstd", "-xf", path, "--strip-components=1", "-C", out])
    (src / "uci/uci_config.h").write_text("/* Default non-debug build */\n")


def c_build(work, cross):
    """Host release DSOs for timing, direct objects only for allocation counters."""
    output = work / "stock"
    output.mkdir()
    src = work / "src"
    env = ["cc", "-Os", "-I.", "-Iuci", "-Iubox/validate", '-DUCI_PREFIX="/usr"']
    uci = [f"uci/{name}.c" for name in ("libuci", "file", "util", "delta", "parse")]
    validator = "ubox/validate/validate.c"
    oracle = HERE / "oracle.c"
    cli = "ubox/validate/cli.c"
    libs = ["-L", output, "-Wl,-rpath,$ORIGIN"]
    run([*env, "-fPIC", "-shared", *uci, "-o", output / "libuci.so"], cwd=src)
    run([*env, "-fPIC", "-shared", validator, *libs, "-luci", "-o", output / "libvalidate.so"], cwd=src)
    for name, file in (("probe", oracle), ("validate_data", cli)):
        run([*env, file, *libs, "-lvalidate", "-luci", "-o", output / name], cwd=src)
    for name, flags in (("empty", []), ("empty-dso", ["-Wl,--no-as-needed", *libs, "-lvalidate", "-luci"])):
        run(["cc", "-Os", "-xc", "-", *flags, "-o", output / name], input=b"int main(void){return 0;}\n")
    run([cross, *env[1:], oracle, "-DRELEASE_DSO", "-ldl", "-o", output / "probe-arm"], cwd=src)

    run([cross, "-Os", "-I", src, HERE / "wire.c", "-ldl", "-o", output / "wire-arm"])
    meter = work / "meter.o"
    run(["cc", "-O2", "-fPIC", "-c", PROJECT / "tools/udhcpc/meter.c", "-o", meter])
    wrapped = [meter, "-Wl,--wrap=malloc,--wrap=calloc,--wrap=realloc"]
    direct = work / "meter/c"
    direct.mkdir(parents=True)
    for name, file in (("probe", oracle), ("validate_data", cli)):
        run([*env, file, validator, *uci, *wrapped, "-o", direct / name], cwd=src)
    return wrapped


def cargo(directory, cross=None, meter=None, native=True):
    env = {k: v for k, v in os.environ.items() if k not in (
        "CARGO_BUILD_TARGET", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS")}
    if "CARGO_TARGET_DIR" in env:
        raise ValueError("use the repository target directories")
    component = directory / "components/uci"
    output = component / "target"
    if cross:
        env["CARGO_BUILD_TARGET"] = TARGET
        env["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER"] = str(cross)
        cache = Path(env.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
        env["RUSTFLAGS"] = (
            f"-Dwarnings --remap-path-prefix={directory}=/build --remap-path-prefix={cache}=/cargo "
            "-Clink-arg=-fuse-ld=bfd -Clink-arg=-Wl,-z,max-page-size=4096 "
            "-Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro -Clink-arg=-Wl,-z,pack-relative-relocs")
        output = output / TARGET
    cmd = ["sh", PROJECT / "tools/cargo.sh", "rustc" if meter else "build",
           "--offline", "--locked", "--release", "--manifest-path", component / "Cargo.toml"]
    if native:
        cmd.extend(["--features", "validation"])
    if meter:
        for option, name in (("--bin", "uci-rs"), ("--example", "validation")):
            run([*cmd, option, name, "--", *(f"-Clink-arg={arg}" for arg in meter)], env=env)
    else:
        extra = ["--example", "validation"] if native else []
        if native and cross:
            extra.extend(["--example", "standalone"])
        run([*cmd, "--bin", "uci-rs", *extra], env=env)
    return output / "release"


@contextmanager
def canonical_checkout():
    # Cargo hashes absolute paths, including paths in a random scratch tree.
    # Refuse to reuse or remove a pre-existing directory. Never override
    # Cargo's target directory or touch another build's shared artifacts.
    root = Path("/tmp/owrt-validate-comparison-v1")
    root.mkdir(mode=0o700)
    try:
        yield root / "repo"
    finally:
        shutil.rmtree(root)


def binaries(work, sources, sdk, base):
    cross, = sdk.glob("toolchain-*/bin/aarch64-openwrt-linux-musl-gcc")
    os.environ["STAGING_DIR"] = str(sdk)
    unpack(work, sources)
    wrap = c_build(work, cross)
    with canonical_checkout() as checkout:
        checkout.mkdir()
        archive = sp.check_output(["git", "-C", PROJECT, "archive", base,
                                   "components/uci", "components/platform"])
        run(["tar", "-xf", "-", "-C", checkout], input=archive)
        prior = cargo(checkout, cross=cross, native=False)
        shutil.copy2(prior / "uci-rs", work / "stock/base-uci")
        checkout.rename(checkout.with_name("previous"))
        for name in ("uci", "platform", "ubus"):
            relative = Path("components") / name
            shutil.copytree(PROJECT / relative, checkout / relative, ignore=shutil.ignore_patterns("target"))
        shutil.copy2(HERE / "standalone.rs", checkout / "components/uci/examples/standalone.rs")
        for path, target, instrument in (("native/arm", cross, None), ("native/host", None, None),
                                         ("meter/rust", None, wrap)):
            out = work / path
            out.mkdir(parents=True)
            result = cargo(checkout, cross=target, meter=instrument)
            shutil.copy2(result / "uci-rs", out / "validate_data")
            shutil.copy2(result / "examples/validation", out / "probe")
            if target:
                shutil.copy2(result / "examples/standalone", out / "standalone")
        # Exercise the actual registration builder, independent of the
        # validation engine. No new production Cargo graph edge.
        wire = checkout / "components/ubus"
        run(["sh", PROJECT / "tools/cargo.sh", "build", "--offline", "--locked", "--target", TARGET,
             "--manifest-path", wire / "Cargo.toml", "--example", "validate_registration"],
            env=dict(os.environ, CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=str(cross)))
        shutil.copy2(wire / "target" / TARGET / "debug/examples/validate_registration",
                     work / "native/arm/wire")
