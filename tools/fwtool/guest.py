"""Diskless QEMU validation with published userspace and a generic Arm kernel."""
import json
import os
from pathlib import Path
import stat
import subprocess as sp
import sys
import tempfile

from lab import HERE, PROJECT, digest, env_path, reference, require
from profiles import CLI, EXTRA

sys.path.insert(0, str(PROJECT / "tools"))
from ujail.lab import Archive
from kmodloader.guest import KERNEL


def ramdisk(root, stage, mode):
    archive = Archive()
    for name in ("tmp/sysinfo", "proc", "etc/config", "sys", "tmp/.uci"):
        archive.add(name, stat.S_IFDIR | 0o755)
    archive.add("dev/console", stat.S_IFCHR | 0o600, dev=(5, 1))
    archive.add("dev/null", stat.S_IFCHR | 0o666, dev=(1, 3))
    archive.add("fwtool-lab", stat.S_IFREG | 0o400, b"DISPOSABLE\n")
    archive.add("image.bin", stat.S_IFREG | 0o400, (root.parent / "v041.bin").read_bytes())
    for name in ("bin/busybox", "usr/bin/ldd", "usr/bin/jshn", "sbin/uci",
                 "lib/libc.so", "lib/ld-musl-aarch64.so.1", "lib/libgcc_s.so.1",
                 "lib/libblobmsg_json.so.20260213", "lib/libubox.so.20260213",
                 "usr/lib/libjson-c.so.5", "usr/lib/libjson-c.so.5.4.0", "lib/functions.sh",
                 "lib/config/uci.sh", "lib/functions/system.sh", "usr/share/libubox/jshn.sh",
                 "usr/libexec/validate_firmware_image"):
        path = root / name
        if path.is_symlink():
            archive.put(name, path)
        else:
            archive.add(name, path.stat().st_mode, path.read_bytes())
    for script in sorted((root / "lib/upgrade").glob("*.sh")):
        archive.put(str(script.relative_to(root)), script)
    for folder in ("bin", "sbin", "usr/bin", "usr/sbin"):
        for path in sorted((root / folder).iterdir()):
            if path.is_symlink() and Path(os.readlink(path)).name == "busybox":
                archive.put(str(path.relative_to(root)), path)
    for path in (CLI, *(EXTRA if mode == "fallback" else [])):
        p = stage / path
        require(not p.is_symlink() and p.stat().st_mode & 0o7777 == 0o755, "unexpected file")
        archive.put(str(path), p)
    archive.put("init", HERE / "guest-init.in")
    archive.add("TRAILER!!!", 0)
    return archive.data


def guest(profiles):
    kernel = env_path("FWTOOL_KERNEL")
    qemu = env_path("FWTOOL_QEMU_SYSTEM")
    require(digest(kernel) == KERNEL, "wrong generic 25.12.6 kernel")
    root = env_path("INPUTS") / "v041"
    reference(root)
    env = dict(os.environ)
    if "FWTOOL_QEMU_LIB" in env:
        env["LD_LIBRARY_PATH"] = env["FWTOOL_QEMU_LIB"]
    report = {"kernel": KERNEL}
    for mode in ("baseline", "fallback", "native-only"):
        with tempfile.TemporaryDirectory() as tmp:
            image = Path(tmp) / "disposable.cpio"
            stage = profiles / ("stage-" + mode)
            image.write_bytes(ramdisk(root, stage, mode))
            command = [qemu, "-M", "virt", "-cpu", "cortex-a53", "-m", "256M", "-accel", "tcg",
                       "-nodefaults", "-display", "none", "-serial", "stdio", "-monitor", "none",
                       "-net", "none", "-no-reboot", "-kernel", kernel, "-initrd", image,
                       "-append", "console=ttyAMA0 rdinit=/init loglevel=3 panic=1"]
            p = sp.run(command, stdin=sp.DEVNULL, stdout=sp.PIPE, stderr=sp.STDOUT, env=env,
                       timeout=150, text=True, errors="replace")
            lines = p.stdout.splitlines()
            tags = [s for s in lines if s.startswith("FW:")]
            require(p.returncode == 0 and tags and tags[-1] == "FW:halt:ok",
                    mode + ":\n" + "\n".join(lines[-45:]))
            require(("FW:validate:stock:1:1:1" in tags) == (mode == "fallback"), "recovery coverage")
            report[mode] = {"entry_sha256": digest(stage / CLI), "events": tags}
            print(mode, tags[-1], file=sys.stderr)
    return report


if __name__ == "__main__":
    print(json.dumps(guest(Path(sys.argv[1]).resolve()), indent=2))
