#!/usr/bin/env python3
"""Secondary full-root comparison including changes outside the downloader.

Called by reproduce.py with verified SDK, compiler environment and trusted
release input. Never touch the input filesystem or a live installation.
"""

import argparse
from pathlib import Path
import json
import os
import shutil
import subprocess as sp
import sys
import tempfile

from reproduce import BASE, IMAGE, ROOT, TARGET, cargo
from fixture import require

sys.path.insert(0, str(ROOT / "packaging/uclient"))
from matrix import build, selector, sha, squash, transact, SERVER, STOCK_SHA, TARGET as COMMAND  # noqa: E402

RPCD = "sbin/rpcd"


def measure(host, image, qemu, work):
    require(sha(image) == IMAGE, "wrong input")
    baseline = work / "baseline"
    baseline.mkdir()
    data = sp.check_output(
        [
            "git",
            "archive",
            BASE,
            *("components/" + name for name in ("rpcd", "uci", "httpd", "ubus", "platform")),
        ],
        cwd=ROOT,
    )
    sp.run(["tar", "-xf", "-"], input=data, cwd=baseline, check=True)
    stats, artifacts, sizes = {}, {}, {}
    for branch, cwd in [("before", baseline), ("after", ROOT)]:
        for component in ("rpcd", "httpd"):
            cargo("build", component, "--release", guest=True, cwd=cwd)
            exe = (
                cwd / "components" / component / "target" / TARGET / "release" / (component + "-rs")
            )
            key = branch + "_" + component
            artifacts[key] = exe
            stats[key] = dict(bytes=exe.stat().st_size, sha256=sha(exe))
    suite = ROOT / "components/uclient/shared/target" / TARGET / "release/httpd-rs"
    root = work / "release"
    sp.check_output(
        [
            host / "bin/unsquashfs4",
            "-strict-errors",
            "-processors",
            "1",
            "-d",
            root,
            "-excludes",
            image,
            "dev/console",
        ]
    )
    for rel in (RPCD, SERVER, COMMAND):
        p = root / rel
        require(p.is_file() and not p.is_symlink() and p.resolve().is_relative_to(root), rel)

    def record(label):
        with tempfile.TemporaryDirectory(dir=work) as tmp:
            sizes[label] = squash(host / "bin/mksquashfs4", root, Path(tmp) / "measured.sq")

    for label in ["before", "after"]:
        shutil.copy(artifacts[label + "_rpcd"], root / RPCD)
        shutil.copy(artifacts[label + "_httpd"], root / SERVER)
        require(sha(root / COMMAND) == STOCK_SHA, "unexpected activation")
        record(label)
    shutil.copy(suite, root / SERVER)
    pkg = build(host, root, suite, work, qemu, True)
    transact(host / "bin/apk", root, "add", pkg)
    choose = selector(root, work)
    choose("native")
    require(sha(root / COMMAND) == sha(suite), "not the active ELF")
    record("shared_fallback")
    choose("stock")
    require(sha(root / COMMAND) == STOCK_SHA, "recovery did not restore original")
    return dict(elf=stats, squashfs=sizes)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for key in ["host", "image", "qemu"]:
        p.add_argument("--" + key, type=Path, required=True)
    a = p.parse_args()
    require(
        os.environ.get("CARGO_NET_OFFLINE") == "true" and not os.getenv("CARGO_TARGET_DIR"),
        "use reproduce.py",
    )
    with tempfile.TemporaryDirectory(prefix="neighbors-") as tmp:
        result = measure(a.host.resolve(), a.image.resolve(), a.qemu.resolve(), Path(tmp))
        print(json.dumps(result, indent=2))
