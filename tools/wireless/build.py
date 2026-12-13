#!/usr/bin/env python3
"""Build a controlled netifd matrix. Only offline, non-bootable size proxies."""
import argparse
import csv
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from check import REPO, check_pins

BASE = "6254af6a83417186080ee5703ff1077645548ad6"
TARGET = "aarch64-unknown-linux-musl"
SOURCE = ["platform", "netifd", "ubus", "uci"]
FLAGS = ("-Clink-arg=-fuse-ld=bfd -Clink-arg=-Wl,-z,max-page-size=4096 "
         "-Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro -Clink-arg=-Wl,-z,pack-relative-relocs")
VARIANTS = {"base": "", "plain": "", "native": "wireless-native",
            "combined": "wireless-native,wan-events"}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def source(root, base):
    if base:
        files = [f"components/{p}" for p in SOURCE]
        data = subprocess.check_output(["git", "archive", BASE, *files], cwd=REPO)
        subprocess.run(["tar", "-xf", "-", "--strip-components=1", "-C", root],
                       input=data, check=True)
    else:
        for name in SOURCE:
            shutil.copytree(REPO/"components"/name, root/name,
                            ignore=shutil.ignore_patterns("target"), copy_function=shutil.copyfile)


def build(root, out, version):
    home = os.environ.get("CARGO_HOME", str(Path.home()/".cargo"))
    flags = f"-Dwarnings --remap-path-prefix={root}=/build --remap-path-prefix={home}=/cargo {FLAGS}"
    feature = VARIANTS[version]
    subprocess.run([REPO/"tools/cargo.sh", "build", "--locked", "--release", "--bins",
                    "--target", TARGET, "--manifest-path", root/"netifd/Cargo.toml",
                    *(["--features", feature] if feature else [])], cwd=REPO,
                   env=dict(os.environ, RUSTFLAGS=flags), check=True)
    elf = root/"netifd/target"/TARGET/"release/netifd-rs"
    for key, marker in [(b"/etc/owrt-wireless-stock", "wireless-native"),
                        (b"/etc/owrt-dhcp-stock", "wan-events")]:
        assert (key in elf.read_bytes()) == (marker in feature)
    shutil.copy2(elf, out/version)
    print(version, elf.stat().st_size, digest(elf), flush=True)


def elf_table(out):
    """The combined interpreter is also a build target, not a rootfs arm."""
    env = dict(os.environ, LC_ALL="C")
    with (out/"elf.csv").open("x") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow("version elf_B text_B data_B bss_B dynamic elf_sha256".split())
        for version in VARIANTS:
            elf = out/version
            info = subprocess.check_output(["readelf", "-W", "-h", "-l", elf],
                                           env=env, text=True)
            assert "AArch64" in info and "INTERP" not in info and "DYNAMIC" not in info
            counts = subprocess.check_output(["size", "-B", elf], env=env, text=True)
            text, data, bss, total = map(int, counts.splitlines()[1].split()[:4])
            assert text + data + bss == total
            writer.writerow([version, elf.stat().st_size, text, data, bss, "no", digest(elf)])


def rootfs(release, out, mksq):
    # SDK and ImageBuilder wrappers of the same upstream tool are distinct.
    assert digest(mksq.with_name(".mksquashfs4.bin")) in {
        "f90939cea60780c8ec188d2dac22b2b4ac2b84cee16fb120480a5d6c5f55c5c2",
        "3d265cd67ce8f057db5a81d17f93c091fe380d93847f94f8f0ab2be6ee7bafe5"}
    check_pins(release)
    with tempfile.TemporaryDirectory(prefix="wifi-sq-") as directory, \
            (out/"sizes.csv").open("x") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow("version elf_B elf_sha256 rootfs_B rootfs_sha256 recovery_B".split())
        work = Path(directory)
        tree = work/"tree"
        shutil.copytree(release, tree, symlinks=True)

        def safe(name):
            p = tree/name
            assert p.resolve().is_relative_to(tree) and not p.is_symlink()
            return p

        epoch = str(int((release/"bin/busybox").stat().st_mtime))
        env = dict(os.environ, SOURCE_DATE_EPOCH=epoch)
        for key in ["LD_PRELOAD", "LD_LIBRARY_PATH"]:
            env.pop(key, None)
        recover = "usr/sbin/owrt-recover-c"
        script = safe("sbin/wifi")
        stock = script.read_bytes()
        original = subprocess.check_output(["git", "show", f"{BASE}:packaging/image/owrt-recover-c"], cwd=REPO)
        backup = safe("usr/libexec/owrt-stock/sbin/wifi")
        assert not backup.exists()
        for version in ("base", "plain", "native", "recovery-control"):
            elf = out/("native" if version == "recovery-control" else version)
            shutil.copyfile(elf, safe("sbin/netifd"))
            safe(recover).write_bytes(original if version == "base" else (REPO/"packaging/image/owrt-recover-c").read_bytes())
            if version == "native":
                backup.parent.mkdir(exist_ok=True, parents=True)
                shutil.copy2(script, backup)
                script.write_bytes(b"#!/sbin/netifd --wifi\n"+stock.split(b"\n", 1)[1])
                assert digest(script) == "242e1aa20356404cab067dc09b3dd7a260ab8cf0c02d95c624872b4fc67d3dd7"
            if version == "recovery-control":
                # Nonfunctional sizing control, NEVER a removal candidate.
                # Remove only the previous script copy from our temporary
                # userspace clone. Recompression can move unrelated blocks.
                backup.unlink()
            sq = work/(version+".sq")
            subprocess.run([mksq, tree, sq, "-nopad", "-noappend", "-root-owned", "-comp", "xz",
                            "-Xpreset", "9", "-Xe", "-Xlc", "0", "-Xlp", "2", "-Xpb", "2", "-b",
                            "256k", "-no-xattrs", "-processors", "1", "-no-progress", "-quiet"],
                           env=env, check=True)
            writer.writerow([version, elf.stat().st_size, digest(elf), sq.stat().st_size, digest(sq),
                             len(stock) if backup.exists() else 0])
            f.flush()


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("release", type=Path)
    p.add_argument("--out", type=Path, required=True, help="a NEW output directory")
    p.add_argument("--mksq", type=Path, required=True)
    p.add_argument("--work", type=Path, default=Path("/tmp/owrt-wireless-matrix"),
                   help="fixed NEW private build slot (removed afterwards)")
    args = p.parse_args()
    args.work = args.work.resolve()
    if args.out.resolve().is_relative_to(args.work):
        p.error("--out must be outside --work")
    args.out.mkdir()
    # The cargo fork keys cached objects by source path as well as flags.
    # Require a fresh private slot, then reuse the same paths for all arms.
    # Stage a candidate snapshot once, before the baseline build.
    slot = args.work
    slot.mkdir(mode=0o700)
    try:
        project = slot/"tree"
        project.mkdir()
        candidate = slot/"next"
        candidate.mkdir()
        source(candidate, False)
        source(project, True)
        build(project, args.out, "base")
        for name in SOURCE:
            (project/name).rename(slot/name)
            (candidate/name).rename(project/name)
        # Reuse target dependencies, but force changed crate sources newer
        # than the baseline (git archive preserves old commit timestamps).
        old = slot/"netifd"/"target"
        old.rename(project/"netifd"/"target")
        for name in SOURCE:
            for path in (project/name/"src").rglob("*.rs"):
                path.touch()
        for name in ("plain", "native", "combined"):
            build(project, args.out, name)
    finally:
        shutil.rmtree(slot)
    elf_table(args.out.resolve())
    rootfs(args.release.resolve(), args.out.resolve(), args.mksq.resolve())
