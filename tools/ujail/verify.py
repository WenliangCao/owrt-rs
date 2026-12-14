#!/usr/bin/env python3
"""Offline Linux CI reproduction. No real device, NIC, host share or privileged host process."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile

import count
from ledger import render
from report import need, receipt
from syscalls import render as dictionary

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
PACK = REPO / "packaging/ujail"
KERNEL = "2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0"
PY = [sys.executable, "-B"]
CARGO = ["sh", REPO / "tools/cargo.sh"]


def run(cmd, **kwargs):
    sp.run(cmd, check=True, cwd=REPO, **kwargs)


def cargo(verb, crate, *extra):
    rows = sp.check_output([*CARGO, verb, "--locked", "--manifest-path",
                            f"components/{crate}/Cargo.toml", "--target", count.ARM,
                            "--message-format", "json", *extra], cwd=REPO, text=True)
    data = [json.loads(row) for row in rows.splitlines()]
    elf, = [Path(row["executable"]) for row in data if row.get("executable")]
    return elf


def build(args, root):
    cc, = args.staging.glob("toolchain-aarch64*/bin/aarch64-openwrt-linux-musl-gcc")
    need(dictionary(cc) == (REPO / "components/ujail/src/syscalls-aarch64.txt").read_text(),
         "pinned AArch64 syscall dictionary drifted")
    need(render(args.sources) == (REPO / "docs/reviews/ujail/source.tsv").read_text(),
         "upstream source coverage changed")
    os.environ.update(CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=str(cc),
                      CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUSTFLAGS=(
                          "-C target-cpu=cortex-a53 -C target-feature=+crt-static"),
                      STAGING_DIR=str(args.staging), CI="true", CARGO_NET_OFFLINE="true")
    builds = args.out / "build"
    run([*PY, PACK / "profiles.py", "--staging", args.staging, "--output", builds, "--controls"])
    count.build(args.staging, root, args.sources, builds)
    for name in ("probe", "static-probe", "bench"):
        src = HERE / (name.removeprefix("static-") + ".c")
        run([cc, "-Wall", "-Wextra", "-Werror", "-Os", "-s",
             *(["-static"] if name.startswith("static-") else []),
             *(["-DUJAIL_CONTIGUOUS"] if name == "bench" and args.contiguous else []),
             "-o", args.out / name, src])
    units = args.out / "unit"
    units.mkdir()
    for crate in ("platform", "ubus", "ujail"):
        path = cargo("test", crate, "--release", "--lib", "--no-run")
        shutil.copy2(path, units / crate)
    shutil.copy2(cargo("build", "ujail", "--example", "peer"), args.out / "peer")


def pack(args):
    with (args.out / "layout.json").open("w") as log:
        run([*PY, PACK / "compare.py", "--host", args.host, "--image", args.image,
             "--builds", args.out / "build", "--out", args.out / "pkg", "--work", args.work],
            stdout=log)


def observe(args, root):
    out = args.out
    with (out / "elf.log").open("w") as log:
        run([*CARGO, "test", "--locked", "--manifest-path", "components/ujail/Cargo.toml",
             "--lib", "--", "--ignored", "--exact", "elf::tests::release_dependencies",
             "--nocapture"], env=dict(os.environ, UJAIL_LAB_REF=str(root)), stdout=log)
    env = os.environ.copy()
    if args.qemu_libs:
        env["LD_LIBRARY_PATH"] = str(args.qemu_libs)
    qemu = [args.qemu, "-machine", "virt", "-cpu", "cortex-a53", "-m", "256", "-accel", "tcg",
            "-nodefaults", "-display", "none", "-monitor", "none", "-serial", "stdio",
            "-nic", "none", "-no-reboot", "-kernel", args.kernel,
            "-append", "console=ttyAMA0 rdinit=/init quiet panic=1"]
    native = ["--native", out / "build/native"]
    with tempfile.TemporaryDirectory(prefix="ujail-vm-") as work:
        archive = Path(work) / "initramfs.cpio"
        for name, mode in [
            ("unit", ["--unit"]),
            ("network", [*native, "--peer", out / "peer"]),
            ("counts", ["--counts", out / "build"]),
            ("only", ["--only", out / "pkg/only-guest"]),
            ("lab", [*native, "--stage", out / "pkg/guest", "--bench"]),
        ]:
            print("VM:", name, file=sys.stderr, flush=True)
            run([*PY, HERE / "lab.py", root, archive, "--tools", out, *mode])
            with (out / (name + ".log")).open("w") as log:
                run([*qemu, "-initrd", archive], env=env, stdin=sp.DEVNULL,
                    stdout=log, stderr=sp.STDOUT, timeout=600)
            lines = (out / (name + ".log")).read_text().splitlines()
            terminal = {"unit": "UNIT_DONE", "network": "NET_DONE 0 0 0", "counts": "COUNT_DONE"}
            need(terminal.get(name, "LAB_DONE 0") in lines and
                 not any(row.startswith(("RESULT ", "FAIL ")) and not row.endswith(" 0")
                         for row in lines), f"{name}: VM failed; inspect {name}.log")
    result = receipt(out)
    need(result["schedule"] == ("contiguous" if args.contiguous else "rotated"),
         "benchmark schedule does not match request")
    (out / "summary.json").write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")
    print(json.dumps(result, sort_keys=True))


def arguments():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("staging", "host", "image", "sources", "kernel", "qemu", "work", "out"):
        p.add_argument("--" + name, type=lambda s: Path(s).resolve(), required=True)
    p.add_argument("--qemu-libs", type=Path)
    p.add_argument("--contiguous", action="store_true",
                   help="reproduce the original case-by-case launch schedule")
    return p.parse_args()


if __name__ == "__main__":
    a = arguments()
    need(os.getuid() != 0 and os.geteuid() != 0, "use an ordinary Linux CI account")
    need(hashlib.sha256(a.kernel.read_bytes()).hexdigest() == KERNEL, "wrong generic test kernel")
    # Compare/image pin checks also apply before the first extraction.
    sys.path.insert(0, str(PACK))
    import compare

    need(compare.sha(a.image) == compare.CHECK["ROOT_SHA"], "wrong input release image")
    for key, digest in compare.TOOLS.items():
        need(compare.sha(a.host / "bin" / key) == digest, f"wrong SDK host binary {key}")
    a.out.mkdir(parents=True)
    with tempfile.TemporaryDirectory(prefix="ujail-release-") as d:
        tree = Path(d) / "root"
        run([a.host / "bin/unsquashfs4", "-strict-errors", "-processors", "1",
             "-d", tree, "-excludes", a.image, "dev/console"], stdout=sp.DEVNULL)
        build(a, tree)
        pack(a)
        observe(a, tree)
