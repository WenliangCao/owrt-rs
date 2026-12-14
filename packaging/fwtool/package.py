#!/usr/bin/env python3
"""Build a local fwtool provider. Preserve hooks; never run them here."""
import argparse
import os
from pathlib import Path
import shutil
import stat
import struct
import subprocess as sp
import sys
import tempfile
import zlib

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "validation"))
from apk_profile import EPOCH, copy_payload, digest, package, require, write_list

CLI = Path("usr/bin/fwtool")
STORE = Path("usr/libexec/owrt-fwtool")
SELECT = Path("usr/sbin/owrt-select-fwtool")
EXTRA = [STORE / "native", STORE / "stock", SELECT]
STOCK = "0b19ce993e83eedcac5a9d742302d717e2aec99fc3055f64cadcd6a3ffa53397"
LIBC = "8afe4bccb74f595fd45e3c499c1e7e2520ac03c0881f439a8ccb994bf8d3ee5b"
LIBGCC = "33a47a54f9d8d901055aa0812dfcb4b1b4630061c9c0052f9b8e267c7279c16c"
VERSION = "2025.10.03~04cd252e"
RELEASES = {"baseline": "901", "fallback": "902", "native-only": "903"}


def executable(path):
    require(not path.is_symlink() and path.is_file()
            and stat.S_IMODE(path.stat().st_mode) == 0o755, "expected regular 0755 ELF")


def verify(binary, qemu):
    executable(binary)
    headers = sp.check_output(["readelf", "-hlWd", binary], text=True,
                              env=dict(os.environ, LC_ALL="C"))
    require("AArch64" in headers and "INTERP" not in headers and "DYNAMIC" not in headers
            and "GNU_STACK" in headers and "RWE" not in headers, "expected static AArch64 ELF")
    # Always test the actual candidate, not an argv[0] alias or a host build.
    prefix = b"firmware" + bytes(8) + b"{}"
    data = prefix + struct.pack(">4sIB3xI", b"FWx0", ~zlib.crc32(prefix) & 0xffffffff, 1, 26)
    p = sp.run([qemu, binary, "-Ti", "-", "-"], input=data, capture_output=True, timeout=15)
    require((p.returncode, p.stdout, p.stderr) == (0, b"{}firmware", b""), "wrong CLI")


def build(root, host, native, qemu, output, mode):
    """Package one explicitly selected, unsigned, offline comparison layout."""
    executable(root / CLI)
    executable(root / "lib/libc.so")
    compiler = root / "lib/libgcc_s.so.1"
    require(not compiler.is_symlink() and compiler.is_file() and digest(compiler) == LIBGCC
            and stat.S_IMODE(compiler.stat().st_mode) == 0o644, "expected compiler runtime")
    require(digest(root / CLI) == STOCK and digest(root / "lib/libc.so") == LIBC
            and os.readlink(root / "lib/ld-musl-aarch64.so.1") == "libc.so",
            "expected original v0.4.1 release")
    require(all(not p.exists() and not p.is_symlink() for p in (root / STORE, root / SELECT)),
            "unexpected existing selection")
    version = VERSION + "-r" + RELEASES[mode]
    output.mkdir(parents=True)
    with tempfile.TemporaryDirectory(dir=output) as temp:
        files = Path(temp) / "files"
        headers = copy_payload(root, files, "fwtool")
        require(headers["V"] == VERSION + "-r1" and headers["A"] == "aarch64_cortex-a53"
                and headers["p"] == "fwtool-any" and headers["D"] == "libc", "wrong provider")
        if mode != "baseline":
            shutil.copyfile(native, files / CLI)
            verify(files / CLI, qemu)
            headers["o"] = "owrt-fwtool"
            headers["U"] = "https://github.com/WenliangCao/owrt-rs"
        if mode == "fallback":
            headers["D"] += " busybox"
            (files / STORE).mkdir(parents=True)
            (files / SELECT.parent).mkdir(parents=True, exist_ok=True)
            shutil.copyfile(files / CLI, files / STORE / "native")
            shutil.copyfile(root / CLI, files / STORE / "stock")
            text = (HERE / "select.in").read_text()
            (files / SELECT).write_text(text.replace("@STOCK@", STOCK).replace(
                "@LIBC@", LIBC).replace("@LIBGCC@", LIBGCC).replace("@NATIVE@", digest(files / CLI)))
            for path in EXTRA:
                (files / path).chmod(0o755)
            write_list(files, "fwtool", add=EXTRA)
        return package(root, host, files, output, headers, version, EPOCH,
                       lifecycle=VERSION + "-r1")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("root", "host", "native", "qemu", "out"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--mode", choices=RELEASES, required=True)
    args = parser.parse_args()
    print(build(args.root.resolve(), args.host.resolve(), args.native.absolute(),
                args.qemu.resolve(), args.out.resolve(), args.mode))
