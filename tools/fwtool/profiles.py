"""Disposable package lifecycle, release-shaped host assembly and recovery roots."""
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess as sp
import sys
import tarfile
import tempfile

from lab import PROJECT, env_path, reference, run
from images import ADD, guarded_apk, inventory
from apk_profile import EPOCH, digest, require

sys.path.insert(0, str(PROJECT / "packaging/fwtool"))
from package import CLI, EXTRA, RELEASES, STOCK, STORE, VERSION, build

BOARD = "xiaomi_mi-router-ax3000t"
SOURCE = "b17aacd2ee31faf64c1d8d99bdb194ae1a4ff68e008ca4f6a504a9985b134174"


def host_inputs(work):
    src = env_path("VERSIONS") / "openwrt-981c978e.tar.gz"
    require(digest(src) == SOURCE, "unexpected OpenWrt checkout")
    scripts = work / "scripts"
    scripts.mkdir()
    with tarfile.open(src) as archive:
        for name in ("sysupgrade-tar.sh", "functions.sh"):
            entry, = [e for e in archive if e.name.endswith("/scripts/" + name)]
            (scripts / name).write_bytes(archive.extractfile(entry).read())
    with tarfile.open(env_path("INPUTS") / "v041.bin") as archive:
        for name in ("kernel", "CONTROL"):
            (work / name).write_bytes(archive.extractfile(f"sysupgrade-{BOARD}/{name}").read())


def assemble(work, sq):
    """Run the pinned tar producer and the three fwtool commands of ci_integrate_image.sh."""
    with tempfile.TemporaryDirectory(dir=work) as folder:
        root = Path(folder)
        image = root / "test.bin"
        run(["sh", work / "scripts/sysupgrade-tar.sh", "--board", BOARD,
             "--kernel", work / "kernel", "--rootfs", sq, image],
            env=dict(os.environ, TOPDIR=str(work), SOURCE_DATE_EPOCH=str(EPOCH),
                     TMPDIR=str(root)), stdout=sp.DEVNULL)
        meta = root / "metadata.json"
        final = root / "final-metadata.json"
        tool = work / "rust/fwtool"
        run([tool, "-i", meta, env_path("INPUTS") / "stock.bin"])
        run([tool, "-I", meta, image])
        run([tool, "-i", final, image])
        require(final.read_bytes() == meta.read_bytes() == sp.check_output(
            [work / "c/fwtool", "-i", "-", image]), "metadata verification failed")
        with tarfile.open(image) as archive:
            for name in ("CONTROL", "kernel", "root"):
                data = archive.extractfile(f"sysupgrade-{BOARD}/{name}").read()
                if name == "root":
                    require(data[:sq.stat().st_size] == sq.read_bytes() and
                            not any(data[sq.stat().st_size:]), "root repack mismatch")
                else:
                    require(data == (work / name).read_bytes(), "changed " + name)
        return {"test_tar_bytes": image.stat().st_size, "test_tar_sha256": digest(image)}


def squash(root, host, work, mode):
    # Fixed clocks permit a byte comparison. Like the input inventory, this
    # fixture excludes device nodes. It is not a distributable image.
    output = work / f"{mode}.sq"
    env = dict(os.environ, STAGING_DIR_HOST=str(host))
    env.pop("SOURCE_DATE_EPOCH", None)
    run([host / "bin/mksquashfs4", root, output, "-nopad", "-noappend", "-root-owned",
         "-comp", "xz", "-Xpreset", "9", "-Xe", "-Xlc", "0", "-Xlp", "2", "-Xpb", "2",
         "-b", "256k", "-no-xattrs", "-block-readers", "4", "-small-readers", "4",
         "-processors", "2", "-all-time", str(EPOCH), "-mkfs-time", str(EPOCH)],
        env=env, stdout=sp.DEVNULL, timeout=360)
    with output.open("rb") as f:
        sb = f.read(48)
    require(sb[:4] == b"hsqs" and struct.unpack_from("<Q", sb, 40)[0] == output.stat().st_size,
            "wrong or padded SquashFS")
    stage = work / f"stage-{mode}"
    files = [CLI, *(EXTRA if mode == "fallback" else [])]
    run([host / "bin/unsquashfs4", "-d", stage, "-processors", "2", "-no-progress", output, *files],
        env=env, stdout=sp.DEVNULL)
    for path in files:
        p = stage / path
        require(not p.is_symlink() and digest(p) == digest(root / path) and
                p.stat().st_mode & 0o7777 == 0o755, "stage mismatch " + str(path))
    return {"squashfs_bytes": output.stat().st_size, "squashfs_sha256": digest(output),
            **assemble(work, output)}


def local(host, root, *args):
    return guarded_apk(host, root, "--repositories-file", "/dev/null", *args)


def hooks(root):
    with tarfile.open(root / "lib/apk/db/scripts.tar.gz") as archive:
        return {entry.name: hashlib.sha256(archive.extractfile(entry).read()).hexdigest()
                for entry in archive if entry.isfile()}


def validate(host, root, before, native, mode):
    original = hooks(env_path("INPUTS") / "v041")
    installed = hooks(root)
    expected = VERSION + "-r" + RELEASES[mode]
    owned = {name: value for name, value in installed.items() if name.startswith("fwtool-")}
    require(len(owned) == 2 and all(name.startswith("fwtool-" + expected + ".") for name in owned)
            and {name.rsplit(".", 1)[-1]: value for name, value in owned.items()} == {
                "pre-deinstall": "2ced9ba9bf579c61b7b690fd037726645207adb95f2ebddf4d47a052ebcc656c",
                "post-upgrade": "653a8b0f41ea75f44cf4db4c0cc317861c990ba8612a353251adf6888516ad09",
            }, "provider lifecycle not preserved")
    require({k: v for k, v in installed.items() if k not in owned}
            == {k: v for k, v in original.items() if not k.startswith("fwtool-")},
            "unrelated script changed")
    listing = Path("lib/apk/packages/fwtool.list")
    paths = inventory(root)
    allowed = {Path(p) for p in ("etc/apk/world", "lib/apk/db/installed", "lib/apk/db/scripts.tar.gz")}
    if mode != "baseline":
        allowed.add(CLI)
    if mode == "fallback":
        allowed.update((listing, STORE, *EXTRA))
    changed = {p for p in before.keys() | paths.keys() if before.get(p) != paths.get(p)}
    require(changed <= allowed, f"unrelated changes {changed - allowed}")
    require(digest(root / CLI) == (STOCK if mode == "baseline" else digest(native)), "wrong entry")
    db = (root / "lib/apk/db/installed").read_text()
    require(db.count("\nP:") == 165, "wrong closure")
    block, = [b for b in db.split("\n\n") if "\nP:fwtool\n" in b]
    expected = "busybox libc" if mode == "fallback" else "libc"
    require("\np:fwtool-any\n" in block and f"\nD:{expected}\n" in block, "provider/depends")
    package_paths = [CLI, *(EXTRA if mode == "fallback" else [])]
    require(set((root / listing).read_text().splitlines()) == {"/" + str(p) for p in package_paths},
            "stale file list")
    for path in [listing, *package_paths]:
        owner = local(host, root, "info", "--who-owns", "/" + str(path))
        require("owned by fwtool-" + VERSION + "-r" + RELEASES[mode] in owner, "owner: " + owner)
    if mode == "native-only":
        require(not any(value == STOCK for _, value in paths.values()), "legacy payload remains")
    return len(changed)


def profiles(work, out):
    out.mkdir()
    root = env_path("INPUTS") / "v041"
    host = env_path("STAGING_DIR_HOST")
    qemu = env_path("QEMU")
    native = work / "arm/fwtool"
    before = reference(root)
    # Use the host executables by path rather than installing them globally.
    (out / "rust").symlink_to(work / "rust", target_is_directory=True)
    (out / "c").symlink_to(work / "c", target_is_directory=True)
    host_inputs(out)
    results = {"untouched": squash(root, host, out, "untouched")}
    for mode in RELEASES:
        apk = build(root, host, native, qemu, out / mode, mode)
        # apk rejects some tmpfs roots: keep this throwaway copy on checkout storage.
        with tempfile.TemporaryDirectory(dir=PROJECT.parent, prefix="fwtool-apk-") as tmp:
            tree = Path(tmp) / "root"
            run(["cp", "-a", root, tree])
            local(host, tree, *ADD, apk)
            changed = validate(host, tree, before, native, mode)
            results[mode] = {"apk_bytes": apk.stat().st_size, "changed_paths": changed,
                             "hooks_compared_on_install_and_reinstall": 2,
                             "apk_sha256": digest(apk), **squash(tree, host, out, mode)}
            local(host, tree, *ADD, "--force-reinstall", apk)
            require(validate(host, tree, before, native, mode) == changed, "reinstall")
            print(mode, results[mode], file=sys.stderr, flush=True)
    return results


if __name__ == "__main__":
    print(json.dumps(profiles(*map(lambda p: Path(p).resolve(), sys.argv[1:])), indent=2))
