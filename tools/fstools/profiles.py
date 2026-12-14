#!/usr/bin/env python3
"""Verify package transactions and extract every executable from the image."""
import fcntl
import json
import subprocess as sp
import lzma
import os
from pathlib import Path
import shutil
import sys
import tarfile
import tempfile

PROJECT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(PROJECT / "tools/validation"), str(PROJECT / "packaging/fstools")]
from images import ADD, guarded_apk, inventory, reference
sys.path.insert(0, str(PROJECT / "packaging/cgi-io"))
from check import SDK_APK, SDK_MK, squash
from fstools_profile import (ALIASES, BACKUP, CONTROL, CONTROL_VERSIONS, DSO, META, MOUNT,
                             RESET, UCI, VERSION, VERSIONS, control,
                             build, closure, digest, require)

HOOKS = Path("lib/apk/db/scripts.tar.gz")
LIST = Path("lib/apk/packages/fstools.list")
DB = Path("lib/apk/db/installed")
BINS = (MOUNT, RESET, *ALIASES)
ALLOWED = {DB, LIST, HOOKS, Path("etc/apk/world"), DSO, *BINS,
           *(BACKUP / p.name for p in BINS)}


def scripts(root):
    with tarfile.open(root / HOOKS) as archive:
        return {member.name.split(".")[-1]: archive.extractfile(member).read()
                for member in archive if member.name.startswith("fstools-")}


def other_scripts(root):
    with tarfile.open(root / HOOKS) as archive:
        return {member.name: archive.extractfile(member).read()
                for member in archive if member.isfile() and not member.name.startswith("fstools-")}


def compress(root, stage, mode, host):
    """Match the SDK's Filogic XZ options, then independently read the image."""
    tools = host / "bin"
    require(digest(tools / ".mksquashfs4.bin") == SDK_MK, "wrong SquashFS tools")
    require(digest(tools / ".apk.bin") == SDK_APK, "wrong apk")
    output = stage / f"{mode}.sq"
    extracted = stage / (mode + "-unpacked")
    info = squash(tools / "mksquashfs4", root, output)
    sp.check_output([tools / "unsquashfs4", "-strict-errors", "-processors", "1",
                     "-d", extracted, output])
    require(inventory(extracted) == inventory(root), "archive contents or permissions drift")
    return info


def apk(host, root, *args):
    # The private throwaway root may itself live on tmpfs. The package is
    # an explicit local input and must never be offered to the running system.
    extra = ("--force-non-repository",) if "add" in args else ()
    return guarded_apk(host, root, "--repositories-file", "/dev/null", *extra, *args)


def validate(host, stock, root, mode, before):
    files = inventory(root)
    changes = {p for p in files.keys() | before.keys() if files.get(p) != before.get(p)}
    allowed = ALLOWED
    if mode in CONTROL_VERSIONS:
        allowed = allowed | {UCI, META / "release.json", META / "rust.sha256"}
        require(f"owned by {CONTROL}-{CONTROL_VERSIONS[mode]}" in
                apk(host, root, "info", "--who-owns", "/" + str(UCI)), "UCI owner")
        require(not (root / UCI).samefile(root / MOUNT), "cross-package link")
        require((digest(root / UCI) == digest(root / MOUNT)) == (mode == "shared"),
                "wrong sharing layout")
        for manifest in ("rust.sha256", "stock.sha256"):
            for row in (root / META / manifest).read_text().splitlines():
                expected, path = row.split()
                require(digest(root / path.lstrip("/")) == expected, "control manifest drift")
    require(changes <= allowed, f"unrelated changes: {changes - allowed}")
    require(scripts(root) == scripts(stock) and len(scripts(stock)) == 2, "lost lifecycle")
    require(other_scripts(root) == other_scripts(stock), "unrelated package scripts changed")
    db = (root / DB).read_text()
    require(db.count("\nP:") == 165, "wrong closure size")
    block, = [b for b in db.split("\n\n") if "\nP:fstools\n" in b]
    require("\np:fstools-any\n" in block and "\nD:libc ubi-utils ubox\n" in block,
            "provider or dependency change")
    version = VERSION if mode == "baseline" else VERSIONS[mode]
    listed = set((root / LIST).read_text().splitlines())
    legacy = mode in ("baseline", "fallback", "rollback")
    wanted = {*BINS}
    if legacy:
        wanted.add(DSO)
    if mode == "fallback":
        wanted.update(BACKUP / p.name for p in BINS)
    require(listed == {"/" + str(p) for p in wanted}, "file list drift")
    for p in wanted | {LIST}:
        output = apk(host, root, "info", "--who-owns", "/" + str(p))
        require("owned by fstools-" + version in output, f"wrong owner: {p}")
    for path in ALIASES:
        require(os.readlink(root / path) == "factoryreset", "alias target")
    require((root / DSO).exists() == legacy, "library presence")
    if mode == "fallback":
        for path in BINS:
            require(digest(root / BACKUP / path.name) == digest(stock / path),
                    "legacy backup drift")
    elif not legacy:
        obsolete = {digest(stock / p) for p in (MOUNT, RESET, DSO)}
        require(not any(h in obsolete for _, h in files.values()), "legacy payload survives")
    if mode == "rollback":
        for path in (*BINS, DSO):
            require(files[path] == before[path], f"rollback mode or contents: {path}")
    require((root / MOUNT).samefile(root / RESET) == (mode in ("fallback", "native-only", "shared", "matched")),
            "applet hardlink state")
    return len(changes)


def boot_image(stage, mode):
    import guest
    with tempfile.TemporaryDirectory(dir=stage) as d:
        image = stage / f"{mode}.sq"
        sandbox = Path(d)
        (sandbox / "ramdisk").write_bytes(guest.initramfs(image, profile=True))
        result = {}
        for case in ("image-first", "image-next"):
            rows = guest.boot(sandbox, case, "image-" + mode)
            require("FS:profile:" + mode in rows, "wrong guest profile")
            result[case] = rows
        return result


def profiles(stock, host, release, work, modes):
    before = reference(stock)
    result = {"closure": closure(stock), "profiles": {}, "image_tests": {}}
    archives = {mode: build(stock, host, release, work / ("pkg-" + mode), mode)
                for mode in (*modes, "rollback")}
    controls = {mode: control(stock, host, release, work / ("ctrl-" + mode), mode)
                for mode in modes if mode in CONTROL_VERSIONS}
    for mode in ("baseline", "baseline-again", *modes):
        with tempfile.TemporaryDirectory(dir=work) as folder:
            stage = Path(folder)
            root = stage / "root"
            shutil.copytree(stock, root, symlinks=True)
            package = archives.get(mode)
            if package:
                extra = [controls[mode]] if mode in controls else []
                apk(host, root, *ADD, package, *extra)
            changed = validate(host, stock, root, mode if package else "baseline", before)
            if "FSTOOLS_LOCK" in os.environ:
                with open(os.environ["FSTOOLS_LOCK"], "a") as lock:
                    fcntl.flock(lock, fcntl.LOCK_EX)
                    size = compress(root, stage, mode, host)
            else:
                size = compress(root, stage, mode, host)
            extracted = stage / (mode + "-unpacked")
            for path in (DSO, *BINS, *(BACKUP / p.name for p in BINS)):
                require((extracted / path).exists() == (root / path).exists(), "unexpected path")
                if (root / path).exists():
                    require(digest(root / path) == digest(extracted / path), "archive data mismatch")
                    require(os.access(root / path, os.X_OK) == os.access(extracted / path, os.X_OK),
                            "execute mode drift")
            require((root / MOUNT).samefile(root / RESET) ==
                    (extracted / MOUNT).samefile(extracted / RESET), "lost hardlink")
            for path in ALIASES:
                require(os.readlink(extracted / path) == "factoryreset", "archive alias drift")
            unique = {(extracted / p).stat().st_ino: extracted / p for p in
                      (*BINS, DSO, *(BACKUP / name.name for name in BINS))
                      if (extracted / p).exists()}
            item = {"changed_paths": changed, "squashfs": size, "payload_inodes": len(unique),
                    "payload_bytes": sum(p.stat().st_size for p in unique.values()),
                    "payload_xz6": sum(len(lzma.compress(p.read_bytes(), preset=6))
                                       for p in unique.values()),
                    "apk": package.stat().st_size if package else 21353,
                    "mount": digest(extracted / MOUNT), "factoryreset": digest(extracted / RESET)}
            if mode in controls:
                require(not (extracted / MOUNT).samefile(extracted / UCI), "cross-owner inode")
                item["trial_uci_apk"] = controls[mode].stat().st_size
                item["trial_uci_elf"] = (extracted / UCI).stat().st_size
            result["profiles"][mode] = item
            print(mode, json.dumps(item, sort_keys=True), flush=True)
            if mode != "baseline-again":
                result["image_tests"][mode] = boot_image(stage, mode)
            if mode in ("fallback", "native-only"):
                # A rollback is a separate immutable image build, never a
                # running overlay switch. The second local package restores
                # both ELFs, both aliases and the original DSO.
                apk(host, root, *ADD, archives["rollback"])
                result[mode + "_rollback_paths"] = validate(host, stock, root, "rollback", before)
    require(result["profiles"]["baseline"] == result["profiles"]["baseline-again"],
            "unstable repeated baseline")
    return result


if __name__ == "__main__":
    release = Path(sys.argv[1]).resolve()
    host = Path(os.environ["STAGING_DIR_HOST"])
    published = Path(os.environ["STOCK_ROOT"])
    modes = ["fallback", "native-only", "split", "matched", "shared"] if len(sys.argv) < 3 else sys.argv[2:]
    with tempfile.TemporaryDirectory(prefix="fstools-profile-") as directory:
        data = profiles(published, host, release, Path(directory), modes)
    print(json.dumps(data, sort_keys=True))
