#!/usr/bin/env python3
"""Build a pinned, inert selector APK. Neither installs nor deploys."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import tempfile

HERE = Path(__file__).resolve().parent
NAME = "owrt-cgi-io"
VERSION = "0.1.0-r1"
STOCK_SHA = "7f468b271f5563cac9ac92ce358906025ffe7da21c0d5fd81dabfd6febf05f5e"
C_VERSION = "2026.07.21~31cb3c89-r1"
HTTP_VERSION = "2026.08.24~373145f7-r1"
SELECTOR = "usr/sbin/owrt-select-cgi-io"
COPY = "usr/libexec/owrt-cgi-io/stock"
TARGET = "usr/libexec/cgi-io"
SERVER = "usr/sbin/uhttpd"
ENTRIES = ("upload", "download", "backup", "exec")


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def require(ok, message):
    if not ok:
        raise ValueError(message)


def offline(apk, root, *args):
    """Only the local database and explicit APK. No index or external downloader.

    The SDK apk can ignore wget's failure and still report a successful
    transaction. Catch the *attempt*, even on zero exit. Its bash launcher
    only needs dirname. Put no actual downloader on PATH.
    """
    with tempfile.TemporaryDirectory(prefix="cgi-apk-", dir="/tmp") as tmp:
        directory = Path(tmp)
        for name in ("bash", "dirname"):
            (directory / name).symlink_to(shutil.which(name))
        trap = directory / "wget"
        marker = directory / "attempt"
        trap.write_text('#!/bin/sh\n: > "$OWRT_CGI_APK_ATTEMPT"\nexit 4\n')
        trap.chmod(0o700)
        proc = sp.run([apk, "--root", root, "--no-network", "--no-cache",
                       "--repositories-file", "/dev/null", *args],
                      env=dict(os.environ, PATH=tmp, OWRT_CGI_APK_ATTEMPT=str(marker)),
                      stdout=sp.PIPE)
        require(not marker.exists(), "apk attempted a repository download")
        proc.check_returncode()
        return proc.stdout


def verify_elf(elf, qemu):
    header = sp.check_output(["readelf", "-hl", elf], text=True)
    require("AArch64" in header and "INTERP" not in header, "expected static Filogic ELF")
    # No session or valid content type; never reaches a backing operation.
    for entry in ENTRIES:
        r = sp.run([qemu, "-0", "cgi-" + entry, elf], env={"LC_ALL": "C"},
                   input=b"", capture_output=True, timeout=5)
        first = b"Status: 200 OK\r\n" if entry == "upload" else b"Status: 400 Invalid form data\r\n"
        require(r.returncode == 255 and r.stdout.startswith(first), f"missing applet: {entry}")


def build(host, root, elf, out, qemu):
    apk = host / "bin/apk"
    stock = root / TARGET
    require(not stock.is_symlink() and stock.resolve().is_relative_to(root)
            and sha(stock) == STOCK_SHA, "wrong upstream CGI helper")
    for package, version in (("cgi-io", C_VERSION), ("uhttpd", HTTP_VERSION)):
        info = offline(apk, root, "query", "--installed", "--fields", "name,version",
                       "--format", "json", package)
        require(json.loads(info) == [{"name": package, "version": version}],
                f"wrong source package: {package}")
    verify_elf(elf, qemu)
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out) as temp:
        files = Path(temp) / "files"
        for name in (COPY, SELECTOR, f"lib/apk/packages/{NAME}.list"):
            (files / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(stock, files / COPY)
        selector = (HERE / "select.in").read_text()
        (files / SELECTOR).write_text(selector.replace("@NATIVE@", sha(elf))
                                    .replace("@STOCK@", STOCK_SHA))
        for name in (COPY, SELECTOR):
            (files / name).chmod(0o755)
        (files / f"lib/apk/packages/{NAME}.list").write_text(f"/{COPY}\n/{SELECTOR}\n")
        epoch = int(os.environ.get("SOURCE_DATE_EPOCH", "1797192260"))
        for file in [files, *files.rglob("*")]:
            os.utime(file, (epoch, epoch))
        dest = out / f"{NAME}-{VERSION}.apk"
        package = Path(temp) / dest.name
        meta = {"name": NAME, "version": VERSION, "arch": "aarch64_cortex-a53",
                "description": "Manual native CGI selection and verified OpenWrt fallback",
                "license": "GPL-2.0-or-later AND (MIT OR Apache-2.0)", "origin": NAME,
                "url": "https://github.com/WenliangCao/owrt-rs",
                "depends": f"cgi-io={C_VERSION} uhttpd={HTTP_VERSION}"}
        args = [arg for k, v in meta.items() for arg in ("--info", f"{k}:{v}")]
        sp.run([host / "bin/fakeroot", "--", apk, "mkpkg", "--files", files,
                "--output", package, *args], env=dict(os.environ, STAGING_DIR_HOST=str(host),
                                                      SOURCE_DATE_EPOCH=str(epoch)), check=True)
        package.replace(dest)
        return dest


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("host", "root", "elf", "out"):
        p.add_argument("--" + name, type=Path, required=True)
    p.add_argument("--qemu", default="qemu-aarch64")
    a = p.parse_args()
    package = build(a.host.resolve(), a.root.resolve(), a.elf.resolve(), a.out.resolve(), a.qemu)
    print(f"{sha(package)}  {package}")
    print(f"Requires /{SERVER} = {sha(a.elf)} for activation.")
