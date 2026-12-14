#!/usr/bin/env python3
"""Build comparable Filogic variants and run the offline APK/recovery matrix."""
import argparse
import io
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import tarfile
import tempfile

from build import require
from check import check

REPO = Path(__file__).resolve().parents[2]
BASE = "6254af6a83417186080ee5703ff1077645548ad6"
CRATES = ("components/httpd", "components/ubus", "components/platform")
TARGET = "aarch64-unknown-linux-musl"


def standalone(root):
    # Keep the actual dispatcher, session query and four applets. Remove
    # daemon roots in a throwaway copy so LTO can drop unrelated code.
    src = root / "components/httpd/src"
    text = (src / "bridge.rs").read_text()
    start = text.index("pub(crate) fn access_query(")
    query = text[start:text.index("\nfn allowed(", start)]
    (src / "main.rs").write_text('''#![forbid(unsafe_code)]
mod cgi_io;
mod bridge {
    use owrt_ubus::BlobBuf;
''' + query + '''
}
fn main() {
    std::process::exit(cgi_io::dispatch().unwrap_or(255));
}
''')


def variants(staging, work):
    toolchain, = staging.glob("toolchain-aarch64*")
    cc = toolchain / "bin/aarch64-openwrt-linux-musl-gcc"
    ar = toolchain / "bin/aarch64-openwrt-linux-musl-ar"
    require(cc.is_file() and ar.is_file(), "expected Filogic SDK compiler")
    cargo_home = Path(os.environ.get("CARGO_HOME", "~/.cargo")).expanduser().resolve()
    env = dict(os.environ, STAGING_DIR=str(staging), CARGO_BUILD_TARGET=TARGET,
               CC_aarch64_unknown_linux_musl=str(cc), AR_aarch64_unknown_linux_musl=str(ar),
               CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=str(cc),
               CARGO_PROFILE_RELEASE_PANIC="abort")

    def build(label):
        root = work / label
        if label == "before":
            tar = sp.check_output(["git", "archive", BASE, *CRATES], cwd=REPO)
            with tarfile.open(fileobj=io.BytesIO(tar)) as tree:
                tree.extractall(root, filter="data")
        else:
            for crate in CRATES:
                shutil.copytree(REPO / crate, root / crate, ignore=shutil.ignore_patterns("target"))
            if label == "separate":
                standalone(root)
        # Pass the same flags to every variant, including their common
        # registry dependencies. No variant-specific target/cache override.
        remap = " ".join(f"--remap-path-prefix={work / name}=/build"
                         for name in ("before", "after", "separate"))
        flags = (f"-Dwarnings {remap} --remap-path-prefix={cargo_home}=/cargo "
                 "-Clink-arg=-fuse-ld=bfd -Clink-arg=-Wl,-z,max-page-size=4096 "
                 "-Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro "
                 "-Clink-arg=-Wl,-z,pack-relative-relocs")
        sp.run(["sh", REPO / "tools/cargo.sh", "build", "--release", "--locked",
                "--manifest-path", "components/httpd/Cargo.toml"], cwd=root,
               env=dict(env, RUSTFLAGS=flags), check=True)
        return root / "components/httpd/target" / TARGET / "release/httpd-rs"

    return build("before"), build("after"), build("separate")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--staging", type=Path, required=True, help="SDK staging_dir")
    parser.add_argument("--host", type=Path, help="defaults to SDK staging_dir/host")
    parser.add_argument("--image", type=Path, required=True, help="v0.4.1 root SquashFS")
    parser.add_argument("--qemu", type=Path, required=True)
    a = parser.parse_args()
    staging = a.staging.resolve()
    host = a.host.resolve() if a.host else staging / "host"
    # The host APK tool refuses transient tmpfs roots. Use a disk-backed
    # TMPDIR for the fixture. The three release trees stay in /tmp.
    with tempfile.TemporaryDirectory(prefix="cgi-io-build-", dir="/tmp") as work, \
            tempfile.TemporaryDirectory(prefix="cgi-io-root-") as root:
        base, native, small = variants(staging, Path(work))
        result = check(host, a.image.resolve(), base, native, small, a.qemu.resolve(), Path(root))
        print(json.dumps(result, indent=2))
