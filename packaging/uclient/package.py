#!/usr/bin/env python3
"""Build a pinned, inactive selector on a disposable v0.4.1 copy."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(HERE.parent / "cgi-io"))
# Reuse #33's SDK repository isolation and masked-download detector.
from build import offline, require, sha  # noqa: E402
from check import SDK_APK  # noqa: E402

STOCK_SHA = "899a27bc08f58cb302ddba34ab09d0e66143cb85f3f3938681cf42379657f13c"
C_VERSION = "2026.06.07~daad21fa-r1"
HTTP_VERSION = "2026.08.24~373145f7-r1"
NAME = "owrt-uclient"
VERSION = "0.1.0-r1"
TARGET = "bin/uclient-fetch"
SELECTOR = "usr/sbin/owrt-select-uclient"
BACKUP = "usr/libexec/owrt-uclient/stock"
PRIVATE = "usr/libexec/owrt-uclient/native"
SERVER = "usr/sbin/uhttpd"
LINK = "usr/bin/wget"
ALT = "lib/apk/packages/uclient-fetch.alternatives"
ARCH = "aarch64_cortex-a53"


def check_elf(elf, qemu, shared):
    header = sp.check_output(["readelf", "-hl", elf], text=True)
    require(
        "AArch64" in header and "INTERP" not in header and os.access(elf, os.X_OK),
        "expected executable static AArch64 artifact",
    )
    for entry in ("uclient-fetch", "wget", "/bin/uclient-fetch", "/usr/bin/wget"):
        result = sp.run(
            [qemu, "-0", entry, elf], env={"LC_ALL": "C"}, input=b"", capture_output=True, timeout=8
        )
        require(
            result.returncode == 1
            and not result.stdout
            and result.stderr.startswith(f"Usage: {entry} [options] <URL>".encode()),
            f"not the downloader: {entry}",
        )
    if shared:
        for entry in ("uhttpd", "httpd-rs", "cgi-upload", "cgi-download", "cgi-exec", "cgi-backup"):
            result = sp.run(
                [qemu, "-0", entry, elf],
                env={"LC_ALL": "C"},
                input=b"",
                capture_output=True,
                timeout=8,
            )
            if entry.startswith("cgi-"):
                require(
                    result.returncode == 255 and result.stdout.startswith(b"Status: "),
                    f"missing isolated CGI applet: {entry}",
                )
            else:
                require(
                    result.returncode == 64 and b"httpd-rs" in result.stderr,
                    "missing daemon argument parser",
                )


def build(host, root, elf, out, qemu, shared):
    apk = host / "bin/apk"
    require(sha(host / "bin/.apk.bin") == SDK_APK, "wrong SDK package tool")
    stock = root / TARGET
    require(
        not stock.is_symlink()
        and stock.resolve().is_relative_to(root)
        and sha(stock) == STOCK_SHA
        and os.access(stock, os.X_OK),
        "wrong stock command",
    )
    require(
        os.readlink(root / LINK) == "/bin/uclient-fetch"
        and (root / ALT).read_text().strip() == "200:/usr/bin/wget:/bin/uclient-fetch",
        "different wget provider",
    )
    pins = {"uclient-fetch": C_VERSION, "libuclient20201210": C_VERSION}
    if shared:
        pins["uhttpd"] = HTTP_VERSION
    for package, version in pins.items():
        data = offline(
            apk,
            root,
            "query",
            "--installed",
            "--fields",
            "name,version",
            "--format",
            "json",
            package,
        )
        require(
            json.loads(data) == [{"name": package, "version": version}],
            f"unexpected package: {package}",
        )
    check_elf(elf, qemu, shared)
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out) as d:
        files = Path(d) / "files"
        items = [BACKUP, SELECTOR] if shared else [BACKUP, SELECTOR, PRIVATE]
        listing = f"lib/apk/packages/{NAME}.list"
        for item in [*items, listing]:
            (files / item).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(stock, files / BACKUP)
        if not shared:
            shutil.copyfile(elf, files / PRIVATE)
        selector = (HERE / "select.in").read_text()
        (files / SELECTOR).write_text(
            selector.replace("@SOURCE@", SERVER if shared else PRIVATE)
            .replace("@STOCK@", STOCK_SHA)
            .replace("@NATIVE@", sha(elf))
        )
        (files / listing).write_text("".join(f"/{item}\n" for item in items))
        for item in items:
            (files / item).chmod(0o755)
        epoch = int(os.environ.get("SOURCE_DATE_EPOCH", "1797192260"))
        for item in [files, *files.rglob("*")]:
            os.utime(item, (epoch, epoch))
        dest = out / f"{NAME}-{VERSION}.apk"
        package = Path(d) / dest.name
        meta = {
            "name": NAME,
            "version": VERSION,
            "arch": ARCH,
            "origin": NAME,
            "description": "Manual native HTTP downloader selection and verified fallback",
            "license": "ISC AND BSD-3-Clause AND (MIT OR Apache-2.0)",
            "url": "https://github.com/WenliangCao/owrt-rs",
            "depends": " ".join(f"{p}={v}" for p, v in pins.items()),
        }
        params = [arg for k, v in meta.items() for arg in ("--info", f"{k}:{v}")]
        sp.run(
            [
                host / "bin/fakeroot",
                "--",
                apk,
                "mkpkg",
                "--files",
                files,
                "--output",
                package,
                *params,
            ],
            check=True,
            env=dict(os.environ, STAGING_DIR_HOST=str(host), SOURCE_DATE_EPOCH=str(epoch)),
        )
        package.replace(dest)
        return dest


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for key in ("host", "root", "elf", "out", "qemu"):
        p.add_argument("--" + key, type=Path, required=True)
    p.add_argument("--layout", choices=["shared", "separate"], required=True)
    a = p.parse_args()
    pkg = build(
        a.host.resolve(),
        a.root.resolve(),
        a.elf.resolve(),
        a.out.resolve(),
        a.qemu.resolve(),
        a.layout == "shared",
    )
    print(f"{sha(pkg)}  {pkg}")
    print(f"Activation requires {sha(a.elf)} at /{SERVER if a.layout == 'shared' else PRIVATE}")
