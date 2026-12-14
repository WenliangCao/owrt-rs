#!/usr/bin/env python3
"""Build a local inert package, never install on a device or run a maintainer script."""
import argparse
import os
from pathlib import Path
import runpy
import shutil
import subprocess as sp
import tempfile

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
# Use the same offline downloader trap, pinned APK and SquashFS comparators
# as the previous independent backend; do not copy this security boundary.
CGI = runpy.run_path(str(HERE.parent / "cgi-io" / "build.py"))
offline, sha, require = (CGI[key] for key in ("offline", "sha", "require"))
STOCK = "b141627f4c2064b69f214ecc1425904544b69b5b2210fb3195f10ad587c48644"
VERSION = "2026.03.13~58eb263d-r1"
ARCH = "aarch64_cortex-a53"
PKG = "owrt-ujail"
ENTRY = "sbin/ujail"
SELECT = "usr/sbin/owrt-select-ujail"
NATIVE = "usr/libexec/owrt-ujail/native"
COPY = "usr/libexec/owrt-ujail/stock"


def package(host, root, native, out, *, experiment=False):
    """The Rust-only package is a disposable rootfs comparison control."""
    version = "0.1.0-r1"
    name = PKG + ("-only" if experiment else "")
    target = root / ENTRY
    require(not target.is_symlink() and target.resolve().is_relative_to(root)
            and sha(target) == STOCK, "expected pinned original ujail")
    header = sp.check_output(["readelf", "-hl", native], text=True)
    require("AArch64" in header and "INTERP" not in header and native.is_file()
            and not native.is_symlink(), "expected static AArch64 candidate")
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out) as folder:
        files = Path(folder) / "files"
        records = {ENTRY: native} if experiment else {NATIVE: native, COPY: target, SELECT: None}
        for path, source in records.items():
            dest = files / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            if source:
                shutil.copyfile(source, dest)
            else:
                script = (HERE / "select.in").read_text()
                dest.write_text(script.replace("@C_SHA@", STOCK).replace("@RUST_SHA@", sha(native)))
            dest.chmod(0o755)
        listing = files / f"lib/apk/packages/{name}.list"
        listing.parent.mkdir(parents=True)
        listing.write_text("".join(f"/{path}\n" for path in records))
        epoch = 1797192260
        for path in [files, *files.rglob("*")]:
            os.utime(path, (epoch, epoch))
        meta = {"name": name, "version": version, "arch": ARCH, "origin": name,
                "description": "OpenWrt native jail" + (" (offline control)" if experiment
                                                     else " with manual recovery"),
                "license": "MIT OR Apache-2.0" if experiment else
                           "GPL-2.0 AND (MIT OR Apache-2.0)",
                "url": "https://github.com/WenliangCao/owrt-rs",
                "depends": "ubusd" if experiment else f"procd-ujail={VERSION} ubusd busybox"}
        args = [item for k, v in meta.items() for item in ("--info", f"{k}:{v}")]
        dest = out / f"{name}-{version}.apk"
        temp = Path(folder) / dest.name
        sp.run([host / "bin/fakeroot", "--", host / "bin/apk", "mkpkg", "--files", files,
                "--output", temp, *args], env=dict(os.environ, STAGING_DIR_HOST=str(host),
                                                  SOURCE_DATE_EPOCH=str(epoch)), check=True)
        temp.replace(dest)
        return dest


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for key in ("host", "root", "native", "out"):
        p.add_argument("--" + key, type=Path, required=True)
    a = p.parse_args()
    file = package(a.host.resolve(), a.root.resolve(), a.native.resolve(), a.out.resolve())
    print(sha(file), file)
