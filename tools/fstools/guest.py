#!/usr/bin/env python3
"""A fresh, offline ARM VM. Only a sparse lab disk created here is writable."""
import fcntl
import gzip
import hashlib
import itertools
import lzma
import os
import platform
from pathlib import Path
import stat
import sys
import shutil
import time
import subprocess
import tempfile
import tarfile

HERE = Path(__file__).resolve().parent
STOCK = Path(os.environ["STOCK_ROOT"])
DEB = Path(os.environ["FSTOOLS_DEB"])
TOOLS = ["ubiattach", "ubimkvol", "ubiblock", "ubiupdatevol", "ubinfo", "ubirename"]
MODULES = ["virtio_blk", "mtd", "mtd_blkdevs", "mtdblock", "ubi", "crc16",
           "deflate", "zstd", "ubifs", "jffs2", "overlay", "squashfs"]
PROGRAMS = ["bin/busybox", "lib/libc.so", "lib/libgcc_s.so.1",
            "lib/libubox.so.20260213", "sbin/kmodloader"]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


class Cpio:
    """newc with reproducible permissions and no host device imports."""
    def __init__(self):
        self.body = bytearray()
        self.ids = itertools.count(1)

    def put(self, name, data=b"", mode=stat.S_IFREG | 0o755, dev=(0, 0)):
        label = name.encode() + b"\0"
        self.body.extend(b"070701")
        for value in (next(self.ids), mode, 0, 0, 1, 0, len(data), 0, 0,
                      *dev, len(label), 0):
            self.body.extend(f"{value:08x}".encode())
        for part in (label, data):
            self.body.extend(part)
            self.body.extend(bytes(-len(self.body) % 4))


def snapshot(work, name, restore=False):
    """Compressed private copies keep the coordinator's temporary RAM bounded."""
    disk = work / "ubi.img"
    backup = work / (name + ".img.gz")
    if restore:
        with gzip.open(backup, "rb") as source, disk.open("wb") as target:
            shutil.copyfileobj(source, target)
    else:
        with disk.open("rb") as source, gzip.open(backup, "wb", compresslevel=1) as target:
            shutil.copyfileobj(source, target)


def new_gpt(work):
    """Create only a new sparse *regular file* under the disposable VM root.
    Its two empty Linux partitions are populated exclusively by guest PID 1.
    """
    import struct
    import uuid
    import zlib

    size = 393216  # 192 MiB, sectors of 512 bytes
    entries = bytearray(16384)
    linux = uuid.UUID("0fc63daf-8483-4772-8e79-3d69d8477de4").bytes_le
    for i, (start, end, label) in enumerate(((2048, 14335, "rootfs"),
                                              (16384, size - 2049, "rootfs_data"))):
        struct.pack_into("<16s16sQQQ72s", entries, 128 * i, linux, uuid.UUID(int=i + 1).bytes_le,
                         start, end, 0, label.encode("utf-16le"))
    protective = bytearray(512)
    protective[450] = 0xee
    struct.pack_into("<II", protective, 454, 1, size - 1)
    protective[510:] = b"\x55\xaa"

    def header(here, other, directory):
        data = bytearray(512)
        struct.pack_into("<8sIIIIQQQQ16sQIII", data, 0, b"EFI PART", 0x10000, 92, 0, 0,
                         here, other, 34, size - 34, uuid.UUID(int=3).bytes_le,
                         directory, 128, 128, zlib.crc32(entries))
        struct.pack_into("<I", data, 16, zlib.crc32(data[:92]))
        return data

    with (work / "ubi.img").open("xb") as f:
        f.write(protective)
        f.write(header(1, size - 1, 2))
        f.write(entries)
        f.seek((size - 33) * 512)
        f.write(entries)
        f.write(header(size - 1, 1, size - 33))


def make_root(work, candidate=None, additions=None, *, entry=HERE / "guest-boot.sh",
              link_same_source=False, restore_scripts=None):
    root = work / "root"
    for d in "bin sbin etc tmp sys proc dev lib mnt rom overlay stage".split():
        (root / d).mkdir(parents=True)
    for name in PROGRAMS + ([] if candidate else ["lib/libfstools.so"]):
        (root / name).write_bytes((STOCK / name).read_bytes())
        (root / name).chmod(0o755)
    for name in ("ubirename", "ubiupdatevol"):
        (root / "sbin" / name).write_bytes((STOCK / "usr/sbin" / name).read_bytes())
        (root / "sbin" / name).chmod(0o755)
    for name in ("mount_root", "factoryreset"):
        path = candidate or STOCK / "sbin" / name
        (root / "sbin" / name).write_bytes(path.read_bytes())
        (root / "sbin" / name).chmod(0o755)
    for name in ("jffs2reset", "jffs2mark"):
        (root / "sbin" / name).symlink_to("factoryreset")
    for name in ("mount umount sh cat sync df mv rm ln mkdir cp sleep echo grep "
                 "poweroff reboot ls sha256sum readlink awk head tail touch dd "
                 "test chmod hexdump true false gzip gunzip zcat tar ps cut wc "
                 "basename dirname sed rmdir").split():
        (root / "bin" / name).symlink_to("busybox")
    (root / "lib/ld-musl-aarch64.so.1").symlink_to("libc.so")
    (root / "run").write_bytes(entry.read_bytes())
    (root / "run").chmod(0o755)
    (root / "etc/rom-proof").write_text("stock\n")
    (root / "owrt-guest-fstools").touch()
    (root / "lib/preinit").mkdir()
    (root / "usr/bin").mkdir(parents=True)
    (root / "usr/bin/ldd").symlink_to("../../lib/libc.so")
    (root / "lib/upgrade").mkdir()
    (root / "etc/init.d").mkdir()
    (root / "etc/diag.sh").write_text('set_state() { [ "$1" = done ]; }\n')
    for path in ["lib/preinit/80_mount_root", "sbin/firstboot", "lib/functions.sh",
                 "lib/upgrade/common.sh", "lib/upgrade/nand.sh", "etc/init.d/done"]:
        if restore_scripts is not None and path in ("lib/preinit/80_mount_root", "etc/init.d/done"):
            shutil.copy(restore_scripts / path, root / path)
        else:
            (root / path).write_bytes((STOCK / path).read_bytes())
            (root / path).chmod(0o755)
    for name in ("passwd", "group", "shadow"):
        (root / "etc" / name).write_bytes(b"fixture:x:1:1:lab:/:/bin/false\n")
    sources = {}
    for name, path in (additions or {}).items():
        target = root / name
        target.parent.mkdir(parents=True, exist_ok=True)
        if link_same_source and path in sources:
            target.hardlink_to(sources[path])
            continue
        sources[path] = target
        with target.open("xb") as file:
            file.write(path.read_bytes())
        target.chmod(0o755)
    image = work / "rom.squashfs"
    subprocess.run([os.environ["SQFS"], root, image, "-noappend", "-all-root",
                    "-comp", "xz", "-b", "256k", "-processors", "1",
                    "-mkfs-time", "1", "-all-time", "1", "-no-progress", "-quiet"],
                   check=True, stdout=subprocess.DEVNULL,
                   env={**os.environ, "LD_LIBRARY_PATH": os.environ["SQFSLIB"]})
    return image


def initramfs(rom, generic=False, profile=False, gpt=False, *, seed_contract=False):
    c = Cpio()
    for name in "bin sbin lib sys proc dev tmp etc new modules stage".split():
        c.put(name, mode=stat.S_IFDIR | 0o755)
    c.put("dev/console", mode=stat.S_IFCHR | 0o600, dev=(5, 1))
    c.put("dev/null", mode=stat.S_IFCHR | 0o600, dev=(1, 3))
    for name in PROGRAMS:
        c.put(name, (STOCK / name).read_bytes())
    for name in TOOLS:
        c.put("sbin/" + name, (STOCK / "usr/sbin" / name).read_bytes())
    c.put("lib/ld-musl-aarch64.so.1", b"libc.so", stat.S_IFLNK | 0o777)
    c.put("sbin/insmod", b"kmodloader", stat.S_IFLNK | 0o777)
    for name in "sh cat mount umount grep sleep switch_root ls poweroff echo mkdir sync dd".split():
        c.put("bin/" + name, b"busybox", stat.S_IFLNK | 0o777)
    if generic or gpt:
        bundle = Path(os.environ["FSTOOLS_ARMSR_ROOT"])
        if digest(bundle) != "8fcb00eb886d9add37e111a4ec43d47d57aa74742281c6a8f348a7a7ec37edb7":
            raise ValueError("unrecognized filesystem fixture tools")
        with tarfile.open(bundle) as archive:
            if gpt:
                c.put("sbin/mkfs.f2fs", archive.extractfile("./usr/sbin/mkfs.f2fs").read())
                c.put("lib/libf2fs.so.10", archive.extractfile("./usr/lib/libf2fs.so.10").read())
            c.put("sbin/mke2fs", archive.extractfile("./usr/sbin/mke2fs").read())
            for name in ("libblkid.so.1", "libext2fs.so.2", "libe2p.so.2", "libuuid.so.1",
                         "libcom_err.so.0"):
                c.put("lib/" + name, archive.extractfile("./usr/lib/" + name).read())
    extras = ["crc32c_generic", "loop", "mbcache", "jbd2", "ext4"] if generic else []
    if gpt:
        extras.extend(["lz4_compress", "lz4hc_compress", "crc32_generic", "f2fs"])
    for mod in MODULES + extras:
        path = next(DEB.glob("usr/lib/modules/*/kernel/**/" + mod + ".ko.xz"))
        c.put("modules/" + mod + ".ko", lzma.decompress(path.read_bytes()))
    # Different absolute header build paths change DWARF and build ID.
    # Reject anything except the same normalized executable driver.
    with tempfile.TemporaryDirectory() as d:
        driver = Path(d) / "block2mtd.ko"
        subprocess.run([os.environ["CC_arm"].removesuffix("gcc") + "objcopy",
                        "--strip-debug", "--remove-section=.note.gnu.build-id",
                        os.environ["FSTOOLS_BLOCK2MTD"], driver], check=True)
        # ARM64 lab uses Debian's arm64 kbuild and native GCC 15.2.
        expected = ("1c1c67f7ba801deb93670d62f6e1435ffcdd70f65dcc3e103115e53deb5ccf36"
                    if platform.machine() == "aarch64" else
                    "fa5b22e3ca1a2ad3f2a8d03e7f32a49d6448abbf1be90b3768b6bbd9e2528223")
        if digest(driver) != expected:
            raise ValueError("unrecognized block2mtd driver")
        c.put("modules/block2mtd.ko", driver.read_bytes())
    image = rom.read_bytes()
    if profile:
        # The SDK emits unpadded images. Pad only the lab volume's transfer
        # unit; the filesystem payload and all its file entries are unchanged.
        image += bytes(-len(image) % 4096)
        probe = "guest-seed.sh" if seed_contract else "guest-profile.sh"
        c.put("profile", (HERE / probe).read_bytes())
    c.put("boot.sqfs", image)
    c.put("init", (HERE / "guest-init.sh").read_bytes().replace(
        b"@MODULES@", " ".join(MODULES).encode()))
    c.put("owrt-guest-fstools")
    c.put("TRAILER!!!")
    return c.body


# Separate correctness workers can overlap. Require the previous pair
# to drain periodically so that a continuous relay of shared locks does
# not keep exclusive builders or measurements waiting until suite end.
PAIRED_TURNS = itertools.count()


def boot(work, phase, kind, point=None):
    if "FSTOOLS_LOCK" in os.environ:
        with open(os.environ["FSTOOLS_LOCK"], "a") as lock:
            paired = os.environ.get("FSTOOLS_PAIRED") == "1"
            exclusive = not paired or phase.startswith(("cost-", "meter-"))
            if not exclusive and next(PAIRED_TURNS) % 3 == 2:
                fcntl.flock(lock, fcntl.LOCK_EX)
            fcntl.flock(lock, fcntl.LOCK_EX if exclusive else fcntl.LOCK_SH)
            return _boot(work, phase, kind, point)
    return _boot(work, phase, kind, point)


def _boot(work, phase, kind, point):
    disk = work / "ubi.img"
    if "," in str(work) or not work.is_absolute() or disk.is_symlink() or (
            disk.exists() and not disk.is_file()):
        raise ValueError("use only the fresh isolated test directory")
    if phase == "gpt-blank":
        new_gpt(work)
    if not disk.exists():
        with disk.open("xb") as file:
            for _ in range(64):
                file.write(b"\xff" * 1048576)
    kernel = next(DEB.glob("boot/vmlinuz-*"))
    if digest(kernel) != "0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65":
        raise ValueError("unrecognized ARM kernel")
    args = [os.environ["FSTOOLS_SYSTEM"], "-M", "virt", "-cpu", "cortex-a53", "-smp", "1",
            "-m", "192M", "-accel", "tcg,tb-size=16", "-nodefaults", "-display", "none",
            "-serial", "stdio", "-monitor", "none", "-net", "none", "-no-reboot",
            "-kernel", kernel, "-initrd", work / "ramdisk",
            "-append", "console=ttyAMA0 rdinit=/init loglevel=4 panic=1 lab=" + phase + " type=" + kind,
            "-drive", f"file={disk},if=none,id=disk,format=raw,cache=writeback",
            "-device", "virtio-blk-pci,drive=disk"]
    if phase.startswith("gpt-"):
        args[args.index("-append") + 1] += " root=/dev/vda1 fstools_overlay_compression_type=zstd"
    if phase.startswith("mtd-"):
        other = work / "jffs.img"
        if not other.exists():
            with other.open("xb") as file:
                file.write(b"\xff" * 8388608)
        args.extend(["-drive", f"file={other},if=none,id=data,format=raw,cache=writeback",
                     "-device", "virtio-blk-pci,drive=data"])
    if point:
        args[args.index("-append") + 1] += " point=" + point
    env = dict(os.environ)
    if "FSTOOLS_SYSTEM_LIB" in env:
        env["LD_LIBRARY_PATH"] = env["FSTOOLS_SYSTEM_LIB"]
    print("booting", phase, flush=True)
    with (work / "log").open("w+b") as output:
        try:
            if point:
                # The only process this can terminate is our own guest. No
                # shutdown, sync command or cleanup code executes after CUT.
                with subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=output,
                                      stderr=subprocess.STDOUT, env=env) as vm:
                    deadline = time.monotonic() + 90
                    try:
                        while vm.poll() is None and time.monotonic() < deadline:
                            if ("FS:CUT:" + point).encode() in (work / "log").read_bytes().splitlines():
                                print("FS:CUT:" + point, flush=True)
                                return ["FS:CUT:" + point]
                            time.sleep(0.01)
                        raise subprocess.TimeoutExpired(args, 90)
                    finally:
                        if vm.poll() is None:
                            vm.kill()
                        vm.wait()
            p = subprocess.run(args, stdin=subprocess.DEVNULL, stdout=output,
                               stderr=subprocess.STDOUT, env=env, timeout=90)
        except subprocess.TimeoutExpired:
            output.seek(0)
            print(output.read().decode(errors="replace")[-3600:],flush=True)
            raise
        output.seek(0)
        lines=output.read().decode(errors="replace").splitlines()
    print("\n".join(s for s in lines if s.startswith(("FS:", "fstools:"))), flush=True)
    if phase == "reboot" and not p.returncode and "FS:reboot-request" in lines and any(
            "reboot: Restarting system" in line for line in lines):
        lines.append("FS:ok:reboot")
        print("FS:ok:reboot", flush=True)
    # A fallback for the wrong reason must not mask a broken probe.
    reasons = {
        "mtd-blank": "unknown or uninitialized data volume",
        "gpt-blank": "unknown or uninitialized data volume",
        "malformed": "unknown or uninitialized data volume",
        "mapped": "incomplete UBI image",
        "missing": "internal data volume not found",
        "depth": "reset depth limit exceeded",
        "no-overlay": "overlay filesystem unavailable",
        "no-overlay-first": "overlay filesystem unavailable",
        "invalid": "invalid .fs_state",
        "stale": "invalid reset request or replacement volume",
        "replacement": "invalid reset request or replacement volume",
    }
    if phase in reasons and not any("fstools: persistent root unavailable: " + reasons[phase]
                                    in line for line in lines):
        raise RuntimeError(f"{phase}: not the intended failure path")
    # Match the kernel errno, not the libc wording. This suite is pinned
    # to one kernel/module set: ELOOP, ENOTDIR, EUCLEAN, ENOENT respectively.
    errors = {"layout": 40, "pivot": 20, "bad-mount": 117, "tail-driver": 2}
    if phase in errors and not any("fstools: persistent root unavailable:" in line and
                                   f"(os error {errors[phase]})" in line for line in lines):
        raise RuntimeError(f"{phase}: not the intended kernel refusal")
    if p.returncode or not lines or "FS:failed" in lines or "FS:ok:" + phase not in lines:
        print("rc", p.returncode, "\n".join(lines[-40:]), flush=True)
        raise RuntimeError("guest failed: " + phase)
    return [s for s in lines if s.startswith(("FS:", "DIRECT "))]


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as d:
        work = Path(d)
        rom = make_root(work, Path(sys.argv[1]) if len(sys.argv)>1 else None)
        (work / "ramdisk").write_bytes(initramfs(rom))
        kind = "rust" if len(sys.argv)>1 else "c"
        cases = ["first", "warm", "clear", "restore", "ram"]
        if kind == "rust":
            cases += ["pending", "invalid", "stale", "layout", "pivot", "missing",
                      "readonly", "archive", "ext-overlay", "ext-direct", "ext-error", "ext-empty",
                      "malformed", "bad-mount", "mapped", "depth", "replacement", "reboot", "rebooted",
                      "arm-offline", "no-overlay", "offline"]
        for phase in cases:
            if phase in ("malformed", "bad-mount", "mapped", "depth", "replacement"):
                snapshot(work, "spare")
                boot(work, phase, kind)
                snapshot(work, "spare", True)
            else:
                boot(work, phase, kind)
