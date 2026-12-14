"""Check the real 80/81 ordering across a v0.4.1 pivot and warm reboot.
Uses the fstools lane's isolated UBI fixture layout, not its implementation.
"""
import lzma
import os
from pathlib import Path
import stat
import subprocess as sp
import tempfile

from guest import Archive, HERE, require, sha

KERNEL = "0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65"
BLOCK = "fa5b22e3ca1a2ad3f2a8d03e7f32a49d6448abbf1be90b3768b6bbd9e2528223"
MODULES = ("virtio_blk mtd mtd_blkdevs mtdblock ubi crc16 deflate zstd ubifs "
           "jffs2 overlay squashfs")
BOOT = ["bin/busybox", "lib/libc.so", "lib/libgcc_s.so.1",
        "lib/libubox.so.20260213", "sbin/kmodloader", "lib/ld-musl-aarch64.so.1"]


def archive(root, deb, module, image, mode):
    out = Archive()
    for name in "sys proc dev tmp etc new modules stage".split():
        out.add(name, stat.S_IFDIR | 0o755)
    out.add("dev/console", stat.S_IFCHR | 0o600, dev=(5, 1))
    out.add("dev/null", stat.S_IFCHR | 0o600, dev=(1, 3))
    for name in BOOT:
        out.put(name, root / name)
    for tool in ("ubiattach", "ubimkvol", "ubiblock", "ubiupdatevol"):
        out.put("sbin/" + tool, root / "usr/sbin" / tool)
    out.add("sbin/insmod", stat.S_IFLNK | 0o777, b"kmodloader")
    for name in "sh cat mount umount grep sleep switch_root ls poweroff echo mkdir sync dd".split():
        out.add("bin/" + name, stat.S_IFLNK | 0o777, b"busybox")
    for mod in MODULES.split():
        path, = deb.glob("usr/lib/modules/*/kernel/**/" + mod + ".ko.xz")
        out.add("modules/" + mod + ".ko", stat.S_IFREG | 0o600, lzma.decompress(path.read_bytes()))
    out.put("modules/block2mtd.ko", module)
    # Preserve the measured SquashFS byte-for-byte; only the block device
    # transport has zero tail alignment for the ROM read-back check.
    rom = image.read_bytes()
    require(len(rom) < 16 * 1024**2, "unexpected ROM size")
    out.add("boot.sqfs", stat.S_IFREG | 0o400, rom + b"\0" * (-len(rom) % 4096))
    out.put("overlay-boot", HERE / "overlay-boot.in")
    out.add("init", stat.S_IFREG | 0o755,
            (HERE / "overlay-init.in").read_bytes().replace(b"@MODULES@", MODULES.encode())
            .replace(b"@PROFILE@", mode.encode()))
    out.add("etc/entropy-disposable", stat.S_IFREG | 0o400)
    out.add("TRAILER!!!", 0)
    return out.data


def verify(root, image, digest, mode, qemu, libs, deb, module):
    require(mode in ("baseline", "installed_stock", "native_only", "control_shared") and sha(image) == digest,
            "different measured profile")
    kernel, = deb.glob("boot/vmlinuz-*")
    require(sha(kernel) == KERNEL and sha(module) == BLOCK, "unexpected UBI test fixture")
    results = {}
    disk = os.memfd_create("entropy-warm-boot")
    try:
        for _ in range(64):
            require(os.write(disk, b"\xff" * 1048576) == 1048576, "guest disk setup")
        with tempfile.TemporaryDirectory() as work:
            work = Path(work)
            initrd = work / "ramdisk"
            initrd.write_bytes(archive(root, deb, module, image, mode))
            for phase in ("first", "warm"):
                args = [qemu, "-M", "virt", "-cpu", "cortex-a53", "-m", "256",
                        "-accel", "tcg,tb-size=16", "-nodefaults", "-display", "none",
                        "-serial", "stdio", "-monitor", "none", "-nic", "none", "-no-reboot",
                        "-kernel", kernel, "-initrd", initrd, "-append",
                        "console=ttyAMA0 rdinit=/init loglevel=3 panic=1 entropy_lab=" + phase,
                        "-drive", f"file=/proc/self/fd/{disk},if=none,id=disk,format=raw",
                        "-device", "virtio-blk-pci,drive=disk"]
                env = dict(os.environ)
                if libs:
                    env["LD_LIBRARY_PATH"] = str(libs)
                p = sp.run(args, stdin=sp.DEVNULL, stdout=sp.PIPE, check=True,
                           env=env, pass_fds=(disk,), timeout=240)
                rows = [s[4:] for s in p.stdout.decode("ascii", "ignore").splitlines()
                        if s.startswith("LAB ")]
                expected = ["disk", "rom", mode, "source", "mounted"]
                if phase == "first" and mode == "installed_stock":
                    expected.append("selected")
                if phase == "warm":
                    expected.append("warm")
                expected.extend(["ready", "durable"])
                if phase == "warm" and mode != "baseline":
                    if mode == "control_shared":
                        expected.append("shared_dispatch")
                    expected.extend(["pending_rejected", "reset_rejected"])
                    if mode == "installed_stock":
                        expected.append("restored")
                require(rows == expected + ["complete"], f"UBI {phase} markers: {rows}")
                results[phase] = rows
    finally:
        os.close(disk)
    return results
