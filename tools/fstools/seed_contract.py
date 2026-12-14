#!/usr/bin/env python3
"""Optional #41 cross-check, not an input to fstools qualification.

Only pinned fixture hashes, a fresh offline APK root, and one anonymous
virtual disk. The guest emits fixed assertion labels, never seed material.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile

import guest
from profiles import ADD, apk, build, compress, digest, reference, require

ENTROPY = {
    "getrandom-2025.10.30~6f78fa49-r947.apk":
        "beb47015d41f96c222a56d67b7192ffacd6c22f23cdf509dc9030162ece18df8",
    "owrt-entropy-core-0.1.0-r947.apk":
        "4d1cefe09c10921601ba7cd7c1a7fa0e6159a327b1aa8ba51923080927dac1ad",
    "urandom-seed-3-r947.apk":
        "1da63bb48eda02e354f3a4cb627b656f51bf6435af59d0b0961af06ae0a25721",
    "urngd-2025.10.03~f17e33d9-r947.apk":
        "3fd3be47c9f9a58841e20f33653d9ed7916f1a6ba2bd5cba5f9a7fc1efb71afe",
}
CASES = [("create", "saved"), ("request", "refused"), ("cleared", "factory")]


def verify(work, release, packages):
    stock = guest.STOCK
    reference(stock)
    host = Path(os.environ["STAGING_DIR_HOST"])
    root = work / "root"
    shutil.copytree(stock, root, symlinks=True)
    package = build(stock, host, release, work / "pkg", "fallback")
    require({p.name: digest(p) for p in packages.glob("*.apk")} == ENTROPY,
            "expected the pinned #41 fallback packages")
    apk(host, root, *ADD, package, *(packages / name for name in ENTROPY))
    require(digest(root / "sbin/mount_root") == digest(release / "fstools-rs")
            == digest(root / "sbin/factoryreset"), "unexpected fstools applets")
    info = compress(root, work, "joint", host)
    initrd = work / "initrd"
    initrd.write_bytes(guest.initramfs(work / "joint.sq", profile=True, seed_contract=True))
    kernel, = guest.DEB.glob("boot/vmlinuz-*")
    require(digest(kernel) == "0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65",
            "unexpected ARM64 kernel")
    env = dict(os.environ)
    if "FSTOOLS_SYSTEM_LIB" in env:
        env["LD_LIBRARY_PATH"] = env["FSTOOLS_SYSTEM_LIB"]
    checks = {}
    disk = os.memfd_create("fstools-seed-lab")
    try:
        for _ in range(64):
            require(os.write(disk, b"\xff" * 1048576) == 1048576, "short scratch write")
        for stage, expected in CASES:
            phase = "image-first" if stage == "create" else "image-next"
            print("checking", stage, flush=True)
            args = [os.environ["FSTOOLS_SYSTEM"], "-M", "virt", "-cpu", "cortex-a53",
                    "-m", "192M", "-smp", "1", "-accel", "tcg,tb-size=16", "-nodefaults",
                    "-display", "none", "-serial", "stdio", "-monitor", "none", "-nic", "none",
                    "-no-reboot", "-kernel", kernel, "-initrd", initrd, "-append",
                    f"console=ttyAMA0 rdinit=/init loglevel=3 panic=1 lab={phase} type=image-{stage}",
                    "-drive", f"file=/proc/self/fd/{disk},if=none,id=disk,format=raw",
                    "-device", "virtio-blk-pci,drive=disk"]
            proc = sp.run(args, stdin=sp.DEVNULL, stdout=sp.PIPE, stderr=sp.DEVNULL,
                          pass_fds=(disk,), env=env, timeout=90, check=True)
            markers = [row for row in proc.stdout.splitlines() if row.startswith(b"FS:seed:")]
            require(markers == [b"FS:seed:hooks", b"FS:seed:" + expected.encode(), b"FS:seed:ok"],
                    f"{stage}: incomplete guest assertions")
            checks[stage] = expected
    finally:
        os.close(disk)
    return {"fstools_package": digest(package), "root": info, "assertions": checks}


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: seed_contract.py REPORT/release ENTROPY/packages/fallback")
    with tempfile.TemporaryDirectory() as d:
        result = verify(Path(d), Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
    print(json.dumps(result, sort_keys=True))
