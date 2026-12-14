"""Check the real 80/81 ordering across a v0.4.1 pivot and warm reboot.
Uses the fstools lane's isolated UBI fixture layout, not its implementation.
"""
import lzma
import os
from pathlib import Path
import shutil
import stat
import subprocess as sp
import tempfile

from guest import Archive, HERE, require, sha

KERNEL = "0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65"
BLOCK = "cb5f0f331a441a96639eec15e3d21aa440e39bd2f63401b6223ebba0ddd03b5a"
MODULES = ("virtio_blk mtd mtd_blkdevs mtdblock ubi crc16 deflate zstd ubifs "
           "jffs2 overlay squashfs")
BOOT = ["bin/busybox", "lib/libc.so", "lib/libgcc_s.so.1",
        "lib/libubox.so.20260213", "sbin/kmodloader", "lib/ld-musl-aarch64.so.1"]


def rom(root, stage, work, mksquashfs):
    tmp = work / "root"
    shutil.copytree(stage, tmp, symlinks=True)
    for d in "bin sbin etc/config tmp sys proc dev lib mnt rom overlay stage".split():
        (tmp / d).mkdir(parents=True, exist_ok=True)
    for name in BOOT + ["lib/libfstools.so", "sbin/mount_root", "sbin/uci",
                        "lib/functions/preinit.sh", "lib/preinit/80_mount_root"]:
        path = tmp / name
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(root / name, path, follow_symlinks=False)
    for name in ("mount umount sh cat sync mv rm ln mkdir cp sleep echo grep readlink touch "
                 "poweroff ls sha256sum dd test chmod dmesg rmdir").split():
        (tmp / "bin" / name).symlink_to("busybox")
    (tmp / "etc/entropy-disposable").touch()
    (tmp / "etc/config/system").write_text("config system\n")
    shutil.copyfile(HERE / "overlay-boot.in", tmp / "run")
    (tmp / "run").chmod(0o755)
    image = work / "rom.squashfs"
    sp.check_output([mksquashfs, tmp, image, "-noappend", "-root-owned", "-comp", "xz",
                     "-b", "256k", "-processors", "1", "-repro-time", "0", "-quiet", "-no-progress"],
                    env={k: v for k, v in os.environ.items() if k != "SOURCE_DATE_EPOCH"})
    return image


def archive(root, deb, module, image):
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
    out.put("boot.sqfs", image)
    out.add("init", stat.S_IFREG | 0o755,
            (HERE / "overlay-init.in").read_bytes().replace(b"@MODULES@", MODULES.encode()))
    out.add("etc/entropy-disposable", stat.S_IFREG | 0o400)
    out.add("TRAILER!!!", 0)
    return out.data


def verify(root, stage, host, qemu, libs, deb, module):
    kernel, = deb.glob("boot/vmlinuz-*")
    require(sha(kernel) == KERNEL and sha(module) == BLOCK, "unexpected UBI test fixture")
    results = {}
    disk = os.memfd_create("entropy-warm-boot")
    try:
        for _ in range(64):
            require(os.write(disk, b"\xff" * 1048576) == 1048576, "guest disk setup")
        with tempfile.TemporaryDirectory() as work:
            work = Path(work)
            image = rom(root, stage, work, host / "bin/mksquashfs4")
            initrd = work / "ramdisk"
            initrd.write_bytes(archive(root, deb, module, image))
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
                           env=env, pass_fds=(disk,), timeout=160)
                rows = [s[4:] for s in p.stdout.decode("ascii", "ignore").splitlines()
                        if s.startswith("LAB ")]
                expected = ["disk", "rom", "source", "mounted",
                            "selected" if phase == "first" else "warm", "ready", "durable"]
                if phase == "warm":
                    expected.extend(["reset_rejected", "restored"])
                require(rows == expected + ["complete"], f"UBI {phase} markers: {rows}")
                results[phase] = rows
    finally:
        os.close(disk)
    return results
