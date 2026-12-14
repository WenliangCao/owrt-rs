"""Offline release-file guest. Anonymous RAM disks; no NIC, shared filesystem or disk export."""
from pathlib import Path
import os
import re
import runpy
import stat
import subprocess as sp
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
Archive = runpy.run_path(str(HERE.parent / "ujail/lab.py"))["Archive"]
CGI = runpy.run_path(str(REPO / "packaging/cgi-io/build.py"))
sha, require = CGI["sha"], CGI["require"]
KERNEL = "2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0"
ARM = "8fcb00eb886d9add37e111a4ec43d47d57aa74742281c6a8f348a7a7ec37edb7"


def image(root, arm, script, extras):
    require(sha(arm) == ARM, "wrong generic armsr root")
    out = Archive()
    out.add("dev/console", stat.S_IFCHR | 0o600, dev=(5, 1))
    out.add("dev/null", stat.S_IFCHR | 0o666, dev=(1, 3))
    out.add("etc/entropy-disposable", stat.S_IFREG | 0o400, b"DISPOSABLE\n")
    for folder in ("proc", "sys", "run", "tmp", "overlay", "mnt", "etc/config", "var/run"):
        out.add(folder, stat.S_IFDIR | 0o755)
    def put(name, path):
        if path.is_symlink():
            out.put(name, path)
        else:
            out.add(name, stat.S_IFREG | stat.S_IMODE(path.stat().st_mode), path.read_bytes())

    for name, file in extras.items():
        put(name, file)
    for pattern in ("lib/*.so*", "usr/lib/*.so*", "etc/passwd", "etc/group", "bin/busybox",
                    "bin/ubus", "sbin/procd", "sbin/ubusd", "usr/bin/jsonfilter",
                    "usr/bin/jshn", "usr/share/libubox/jshn.sh", "etc/rc.common",
                    "lib/functions.sh", "lib/functions/*.sh", "sbin/uci", "sbin/urngd", "usr/bin/getrandom",
                    "sbin/urandom_seed", "lib/preinit/81_urandom_seed", "etc/init.d/urngd",
                    "etc/init.d/urandom_seed", "etc/rc.d/S00urngd", "etc/rc.d/S99urandom_seed"):
        for path in sorted(root.glob(pattern)):
            put(str(path.relative_to(root)), path)
    for directory in ("bin", "sbin", "usr/bin", "usr/sbin"):
        for path in sorted((root / directory).iterdir()):
            if path.is_symlink() and Path(os.readlink(path)).name == "busybox":
                put(str(path.relative_to(root)), path)
    # Borrow only mke2fs and missing DT_NEEDED libraries from the same
    # version as the VM kernel. All application files come from v0.4.1.
    with tarfile.open(arm) as archive:
        for f in archive:
            name = f.name.removeprefix("./")
            if name == "usr/sbin/mke2fs" or re.fullmatch(
                    r"usr/lib/lib(ext2fs|com_err|e2p|blkid|uuid)\.so[.0-9]+", name):
                if f.issym():
                    out.add(name, stat.S_IFLNK | 0o777, os.fsencode(f.linkname))
                elif f.isfile():
                    out.add(name, stat.S_IFREG | 0o755, archive.extractfile(f).read())
    out.put("init", HERE / "init.in")
    out.put("preload", HERE / "preload.in")
    out.put("run-case", script)
    out.add("TRAILER!!!", 0)
    return out.data


def boot(qemu, libs, kernel, ramdisk, *, timeout=180, cpu="cortex-a53", independent=False):
    require(sha(kernel) == KERNEL, "wrong 25.12.6 armsr kernel")
    # Not a persistent file or an overlay on a host volume. The last close
    # destroys the guest block device; no path to retain or export it.
    disk = os.memfd_create("entropy-guest")
    other = None
    try:
        os.ftruncate(disk, 32 * 1024 * 1024)
        with tempfile.TemporaryDirectory() as work:
            initrd = Path(work) / "initramfs.cpio"
            initrd.write_bytes(ramdisk)
            cmd = [qemu, "-machine", "virt", "-cpu", cpu, "-m", "256",
                   "-accel", "tcg,tb-size=16", "-nodefaults", "-display", "none", "-monitor", "none",
                   "-serial", "stdio", "-nic", "none", "-no-reboot", "-kernel", kernel,
                   "-append", "console=ttyAMA0 rdinit=/init quiet panic=1 entropy_lab=1",
                   "-initrd", initrd, "-drive",
                   f"file=/proc/self/fd/{disk},if=none,id=volatile,format=raw",
                   "-device", "virtio-blk-device,drive=volatile"]
            disks = (disk,)
            if independent:
                # A second, distinct ext4 superblock: no host backing file.
                other = os.memfd_create("entropy-separate")
                os.ftruncate(other, 16 * 1024 * 1024)
                cmd[cmd.index("-append") + 1] += " entropy_independent=1"
                cmd.extend(["-drive", f"file=/proc/self/fd/{other},if=none,id=independent,format=raw",
                            "-device", "virtio-blk-device,drive=independent"])
                disks = (disk, other)
            env = dict(os.environ)
            if libs:
                env["LD_LIBRARY_PATH"] = str(libs)
            result = sp.run(cmd, env=env, stdin=sp.DEVNULL, stdout=sp.PIPE,
                            pass_fds=disks, timeout=timeout, check=True)
            rows = [r[4:] for r in result.stdout.decode("ascii", "ignore").splitlines()
                    if re.fullmatch("LAB [a-zA-Z0-9_ .:-]{1,256}", r)]
            require(rows and rows[-1] == "end 0", "guest failure: " + repr(rows[-20:]))
            return rows[:-1]
    finally:
        os.close(disk)
        if other is not None:
            os.close(other)
