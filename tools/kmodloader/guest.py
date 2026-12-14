#!/usr/bin/env python3
"""Compare the stock OpenWrt armsr loader and an unmodified candidate in
fresh RAM-only guests. No host filesystems, devices, network or firmware."""
import hashlib
import itertools
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tarfile
import tempfile

KERNEL = "2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0"
ROOT = "8fcb00eb886d9add37e111a4ec43d47d57aa74742281c6a8f348a7a7ec37edb7"
HERE = Path(__file__).parent


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def initramfs(root, replacement):
    result = bytearray()
    counter = itertools.count(1)

    def add(name, data=b"", mode=stat.S_IFREG | 0o644, dev=(0, 0)):
        label = name.encode() + b"\0"
        result.extend(b"070701")
        for value in (next(counter), mode, 0, 0, 1, 0, len(data), 0, 0,
                      *dev, len(label), 0):
            result.extend(f"{value:08x}".encode())
        for part in (label, data):
            result.extend(part)
            result.extend(bytes(-len(result) % 4))

    for d in ("bin", "sbin", "etc", "etc/modules-boot.d", "etc/modules.d",
              "proc", "sys", "dev", "lib", "lib/modules", "lib/modules/6.12.112"):
        add(d, mode=stat.S_IFDIR | 0o755)
    for name, major, minor in (("console", 5, 1), ("null", 1, 3), ("kmsg", 1, 11)):
        add("dev/" + name, mode=stat.S_IFCHR | 0o600, dev=(major, minor))
    with tarfile.open(root) as tar:
        for path in ("bin/busybox", "lib/libc.so", "lib/libgcc_s.so.1",
                     "lib/libubox.so.20260213", "sbin/kmodloader",
                     *("lib/modules/6.12.112/" + n for n in
                       ("modules.builtin", "modules.builtin.modinfo", "crc-ccitt.ko",
                        "slhc.ko", "ppp_generic.ko", "pppox.ko", "pppoe.ko"))):
            if replacement and path == "sbin/kmodloader":
                data = replacement.read_bytes()
            else:
                data = tar.extractfile("./" + path).read()
            add(path, data, stat.S_IFREG | 0o755)
    add("bin/sh", b"busybox", stat.S_IFLNK | 0o777)
    add("lib/ld-musl-aarch64.so.1", b"libc.so", stat.S_IFLNK | 0o777)
    for name in ("lsmod", "modprobe", "insmod", "rmmod", "modinfo"):
        add("sbin/" + name, b"/sbin/kmodloader", stat.S_IFLNK | 0o777)
    add("etc/modules.conf")
    add("etc/modules-boot.d/10-crc", b"crc-ccitt\n")
    add("etc/modules.d/10-crc", b"crc_ccitt\n")
    add("etc/modules.d/ppp", b"pppoe\n")
    add("owrt-kmod-guest")
    add("init", (HERE / "guest-init.sh").read_bytes(), stat.S_IFREG | 0o755)
    add("TRAILER!!!")
    return result


def qemu_env():
    env = dict(os.environ)
    if "KMOD_QEMU_LIB" in env:
        env["LD_LIBRARY_PATH"] = env["KMOD_QEMU_LIB"]
    return env


def guest(qemu, kernel, root, candidate):
    with tempfile.TemporaryDirectory() as d:
        image = Path(d) / "ramdisk"
        image.write_bytes(initramfs(root, candidate))
        p = subprocess.run([qemu, "-M", "virt", "-cpu", "cortex-a53", "-m", "256M",
                            "-accel", "tcg", "-nodefaults", "-display", "none",
                            "-serial", "stdio", "-monitor", "none", "-net", "none",
                            "-no-reboot", "-kernel", kernel, "-initrd", image,
                            "-append", "console=ttyAMA0 rdinit=/init loglevel=3 panic=1"],
                           stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, env=qemu_env(), timeout=120)
    lines = p.stdout.decode(errors="replace").splitlines()
    result = [line for line in lines if line.startswith("KM:")]
    if p.returncode or not result or result[-1] != "KM:halt:ok":
        raise RuntimeError("\n".join(lines[-50:]))
    return result


def run(qemu, kernel, root, candidate):
    if (digest(kernel), digest(root)) != (KERNEL, ROOT):
        raise SystemExit("unexpected OpenWrt release files")
    oracle = guest(qemu, kernel, root, None)
    rust = guest(qemu, kernel, root, candidate)
    for i, (a, b) in enumerate(itertools.zip_longest(oracle, rust)):
        if a != b:
            raise RuntimeError(f"mismatch after {rust[max(0, i-4):i]}: {a} != {b}")
    return {"kernel": KERNEL, "rootfs": ROOT, "candidate": digest(candidate),
            "verdicts": [s for s in rust if not s.startswith("KM:hash:")],
            "matched_sha256": hashlib.sha256("\n".join(rust).encode()).hexdigest()}


if __name__ == "__main__":
    print(json.dumps(run(*map(Path, sys.argv[1:])), indent=2))
