#!/usr/bin/env python3
"""Build a host -Os dynamic control from verified OpenWrt source archives."""

import argparse
import hashlib
from pathlib import Path
import shutil
import subprocess as sp

SOURCES = {
    "uclient-2026.06.07~daad21fa.tar.zst": "35c51545ee092b816249799d283838ffba904292636c495818d864c56b554fe0",
    "libubox-2026.06.19~7dd12784.tar.zst": "82f1a83069c0636722fc1c57d567a21f8b14d14904c8bf10059d2a467edd2a10",
    "ustream-ssl-2026.03.01~99f1c0db.tar.zst": "631ce829a510895cdf0bcfa48970e963e6c910ccd09718b90d85e455ec35f290",
}


def control(source, out):
    out.mkdir(parents=True, exist_ok=False)
    roots = []
    for name, digest in SOURCES.items():
        path = source / name
        if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            raise ValueError(f"{name}: wrong source revision")
        sp.run(["tar", "--zstd", "-xf", path, "-C", out], check=True)
        roots.append(out / name.removesuffix(".tar.zst"))
    client, ubox, tls = roots
    include = out / "include/libubox"
    include.mkdir(parents=True)
    for header in [*ubox.glob("*.h"), tls / "ustream-ssl.h"]:
        shutil.copy(header, include / header.name)

    def build(src, modules, target, libs):
        flags = ["-shared"] if target.endswith(".so") else []
        sp.run(
            [
                "cc",
                "-Os",
                "-g",
                "-fPIC",
                "-std=gnu99",
                "-I",
                include.parent,
                *flags,
                *[src / (module + ".c") for module in modules.split()],
                "-o",
                out / target,
                "-L",
                out,
                "-Wl,-rpath,$ORIGIN",
                *["-l" + lib for lib in libs],
            ],
            check=True,
        )

    build(
        ubox,
        "avl avl-cmp blob blobmsg uloop usock ustream ustream-fd vlist utils safe_list "
        "runqueue md5 kvlist ulog base64 udebug udebug-remote",
        "libubox.so",
        [],
    )
    build(
        tls,
        "ustream-ssl ustream-io-openssl ustream-openssl",
        "libustream-ssl.so",
        ["ubox", "ssl", "crypto", "m"],
    )
    build(client, "uclient uclient-http uclient-utils", "libuclient.so", ["ubox", "dl"])
    build(client, "uclient-fetch progress", "uclient-fetch", ["uclient", "ubox"])
    return out / "uclient-fetch"


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    a = p.parse_args()
    print(control(a.source.resolve(), a.out.resolve()))
