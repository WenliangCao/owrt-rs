#!/usr/bin/env python3
"""Build a separate link-only direct allocation count control. Never ship."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess as sp
import tempfile

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
PINS = {
    "procd-2026.03.13~58eb263d": "8bd86938479609045e1ceebed904e4f5cb96fdb38220d41c3579b7e764fbb05b",
    "uci-2025.12.02~66127cd7": "ff23a9825aeac8da14a7142e985d598043c0287a463279f24863c580622bf18d",
    "ubus-2026.06.28~24864e78": "33072c12e6d9a1fd59e3774f029575df61393b5a465486726609ff59314b8a84",
    "libubox-2026.06.19~7dd12784": "82f1a83069c0636722fc1c57d567a21f8b14d14904c8bf10059d2a467edd2a10",
}
ARM = "aarch64-unknown-linux-musl"


def unpack(inputs, work):
    for name, digest in PINS.items():
        archive = inputs / f"{name}.tar.zst"
        if hashlib.sha256(archive.read_bytes()).hexdigest() != digest:
            raise ValueError(f"source mismatch: {name}")
        sp.run(["tar", "--zstd", "-xf", archive, "-C", work], check=True)
        (work / name.partition("-")[0]).symlink_to(name, target_is_directory=True)


def link_inputs(work, cc, env, inputs, libraries):
    # The release strips ELF section headers; ld cannot consume those DSOs
    # directly. Build matching link-only providers from pinned headers/source.
    # No generated DSO is ever copied to the guest: check DT_NEEDED below.
    archive = inputs / "json-c-0.18-nodoc.tar.gz"
    if hashlib.sha256(archive.read_bytes()).hexdigest() != \
            "602cdefc1d2aab8318fc0814b7ce7d59e72514d4276ca3eff92f35f86cf1c160":
        raise ValueError("JSON header mismatch")
    sp.run(["tar", "-xzf", archive, "-C", work], check=True)
    js = work / "json-c-0.18"
    (js / "json_config.h").write_text("#define JSON_C_HAVE_INTTYPES_H 1\n")
    (js / "json.h").write_text("".join(
        line for line in (js / "json.h.cmakein").read_text().splitlines(True)
        if not line.startswith("@")))
    modules = [
        ("libubox", "avl avl-cmp blob blobmsg uloop usock vlist utils"),
        ("ubus", "libubus libubus-io libubus-obj libubus-sub libubus-req libubus-acl"),
        ("uci", "libuci file util delta parse blob"),
        ("libubox", "blobmsg_json"),
    ]
    for filename, (module, sources) in zip(libraries, modules, strict=True):
        sp.run([cc, "-Os", "-std=gnu99", "-fPIC", "-shared", "-I", work,
                "-I", work / "uci", "-I", js, "-DUBUS_MAX_MSGLEN=1048576",
                '-DUBUS_UNIX_SOCKET="/var/run/ubus/ubus.sock"', f"-Wl,-soname,{filename}",
                *[n + ".c" for n in sources.split()], "-o", work / filename],
               cwd=work / module, env=env, check=True)


def build(staging, root, inputs, out):
    out.mkdir(parents=True, exist_ok=True)
    cc, = staging.glob("toolchain-aarch64*/bin/aarch64-openwrt-linux-musl-gcc")
    env = dict(os.environ, STAGING_DIR=str(staging),
               CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=str(cc))
    with tempfile.TemporaryDirectory(prefix="ujail-count-") as directory:
        work = Path(directory)
        unpack(inputs, work)
        (work / "uci/uci_config.h").write_text("/* no debug options */\n")
        for stem in ["syscall", "capabilities"]:
            data = sp.check_output(["sh", f"make_{stem}_h.sh", cc], cwd=work / "procd", env=env)
            (work / "procd" / f"{stem}-names.h").write_bytes(data)
        counter = work / "counter.o"
        sp.run([cc, "-Os", "-fPIC", "-ffunction-sections", "-Wall", "-Wextra", "-Werror",
                "-c", HERE / "counter.c", "-o", counter], check=True, env=env)
        hooks = [f"-Wl,--wrap={fn}" for fn in
                 ["malloc", "calloc", "realloc", "posix_memalign", "strdup", "strndup", "asprintf"]]
        modules = ["jail", "cgroups", "cgroups-bpf", "elf", "fs", "capabilities", "netifd", "seccomp-oci"]
        libraries = ["libubox.so.20260213", "libubus.so.20251202", "libuci.so.20250120",
                     "libblobmsg_json.so.20260213"]
        link_inputs(work, cc, env, inputs, libraries)
        sp.run([cc, "-Os", "-s", "-DSECCOMP_SUPPORT", "-std=gnu99", "-I", work,
                "-I", work / "uci", "-I", work / "ubus", *[f"jail/{n}.c" for n in modules],
                *hooks, counter, "-Wl,--allow-shlib-undefined", *[work / n for n in libraries],
                f"-Wl,-rpath-link={root}/lib", f"-Wl,-rpath-link={root}/usr/lib",
                "-o", out / "count-c"], check=True, cwd=work / "procd", env=env)
        imports = sp.check_output(["readelf", "-d", out / "count-c"], text=True)
        for lib in libraries:
            if f"[{lib}]" not in imports or not (root / "lib" / lib).is_file():
                raise ValueError(f"unresolved release dependency: {lib}")
        # Separate crate copy, same versioned inputs; no cache override.
        for crate in ("platform", "ubus", "uci", "ujail"):
            folder = Path("components") / crate
            shutil.copytree(REPO / folder, work / folder, ignore=shutil.ignore_patterns("target"))
        sp.run(["sh", REPO / "tools/cargo.sh", "rustc", "--release", "--locked",
                "--manifest-path", "components/ujail/Cargo.toml",
                "--bin", "ujail-rs", "--target", ARM, "--", f"-Clink-arg={counter}",
                *["-Clink-arg=" + arg for arg in hooks], "-Clink-arg=-lc"],
               cwd=work, env=dict(env, RUSTFLAGS="-Ctarget-cpu=cortex-a53 -Ctarget-feature=+crt-static"),
               check=True)
        shutil.copy2(work / "components/ujail/target" / ARM / "release/ujail-rs", out / "count-r")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for key in ("staging", "release", "sources", "out"):
        p.add_argument("--" + key, type=Path, required=True)
    a = p.parse_args()
    build(a.staging.resolve(), a.release.resolve(), a.sources.resolve(), a.out.resolve())
