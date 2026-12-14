#!/usr/bin/env python3
"""Run the pinned comparison on Linux, with no board, shared mount or network."""
import argparse
from contextlib import contextmanager
import fcntl
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile

import compile_applets
import firmware
import guest
from guest import HERE, REPO, require, sha
import ledger
import metrics
import overlay

sys.path.insert(0, str(REPO / "packaging/entropy"))
import package


@contextmanager
def reservation(lock, name):
    """Optional inter-job resource limit for small, shared CI machines."""
    if lock is None:
        print("running", name, file=sys.stderr, flush=True)
        yield
        return
    with lock.open("a") as fp:
        fcntl.flock(fp, fcntl.LOCK_EX)
        print("running", name, file=sys.stderr, flush=True)
        yield


def write_json(path, data):
    path.write_text(json.dumps(data, indent=2, sort_keys=True) + "\n")


def scenario(a, root, builds, packages, name):
    extras = {"probe": builds / "probe"}
    timer = "cortex-a53,cntfrq=24000000"
    script = HERE / "check.in"
    if name == "baseline":
        extras["baseline-only"] = HERE / "preload.in"
    elif name == "counts":
        script = HERE / "count.in"
        for app in ("getrandom", "urandom_seed", "load-urandom-seed"):
            extras["count-r/" + app] = builds / "count-r"
        extras["count-c/getrandom"] = builds / "count-c"
    else:
        stage = packages / ("native-only-guest" if name == "only" else "fallback-guest")
        require(stage.is_dir(), "missing APK staging directory")
        extras.update({str(p.relative_to(stage)): p for p in stage.rglob("*")
                       if p.is_file() or p.is_symlink()})
        if name == "bench":
            script = HERE / "bench.in"
        elif name == "health":
            timer = "cortex-a53"
        else:
            require(name in ("dual", "only"), "unknown guest")
            extras["functional-clock"] = HERE / "preload.in"
    ramdisk = guest.image(root, a.arm_root, script, extras)
    rows = guest.boot(a.qemu, a.qemu_libs, a.kernel, ramdisk, timeout=300, cpu=timer,
                      independent=name in ("dual", "health", "only"))
    result = metrics.validate(rows, name)
    return rows, result


def compare(a, root, builds, packages, work):
    # The source tree is extracted only from the digest-verified public
    # release. Never inventory a live or previously booted filesystem.
    package.stock(a.host, a.image, root)
    ledger.check(a.sources, root)
    layout = package.compare(a.host, root, builds, packages, work,
                             lambda name: reservation(a.lab_lock, name))
    write_json(a.out / "layout.json", layout)
    return layout["profiles"]


def guests(a, root, builds, packages, profiles):
    report = {}
    for name in ("dual", "health", "only", "baseline", "counts", "bench"):
        with reservation(a.lab_lock, name):
            rows, summary = scenario(a, root, builds, packages, name)
        (a.out / (name + ".log")).write_text("\n".join(rows) + "\n")
        report[name] = summary
    report["pivot"] = {}
    for mode in ("baseline", "installed_stock", "native_only", "control_shared"):
        with reservation(a.lab_lock, "pivot-" + mode):
            report["pivot"][mode] = overlay.verify(
                root, root.parent / (mode + ".sq"), profiles[mode]["sha256"], mode,
                a.qemu, a.qemu_libs, a.debian_root, a.block2mtd)
    write_json(a.out / "metrics.json", report)
    return report


def run(a):
    require(os.getuid() != 0 and os.geteuid() != 0, "use a regular Linux CI account")
    require(sha(a.arm_root) == guest.ARM and sha(a.kernel) == guest.KERNEL,
            "wrong OpenWrt guest artifacts")
    require(sha(a.image) == package.CGI["ROOT_SHA"], "unexpected release root")
    release = firmware.verify(a.release, a.image)
    a.out.mkdir(mode=0o700, parents=True, exist_ok=False)
    builds = a.out / "build"
    packages = a.out / "packages"
    sp.run([sys.executable, "-B", "tools/check_python.py", "tools/entropy/test_metrics.py"],
           check=True, cwd=REPO)
    write_json(a.out / "firmware.json", release)
    with reservation(a.lab_lock, "build"):
        compile_applets.build(a.staging, a.qemu_user, a.sources, builds)
    with tempfile.TemporaryDirectory(dir=a.work, prefix="entropy-apk-") as workdir:
        work = Path(workdir)
        root = work / "public"
        profiles = compare(a, root, builds, packages, work)
        guests(a, root, builds, packages, profiles)
    print("verified release, native+fallback, experimental native-only; no hardware claim")


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("staging", "host", "image", "release", "sources", "kernel", "arm-root",
                 "qemu", "qemu-user", "debian-root", "block2mtd", "work", "out"):
        parser.add_argument("--" + name, type=lambda s: Path(s).resolve(), required=True)
    parser.add_argument("--qemu-libs", type=Path)
    parser.add_argument("--lab-lock", type=Path)
    return parser.parse_args()


if __name__ == "__main__":
    run(arguments())
