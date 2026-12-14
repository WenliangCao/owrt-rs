#!/usr/bin/env python3
"""Build a local fstools provider for a fresh offline image. Never install it."""
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "packaging/validation"))
from apk_profile import (CONTROL, EPOCH, META, UCI, copy_payload, digest, package, record, require, write_list)

DSO = Path("lib/libfstools.so")
MOUNT = Path("sbin/mount_root")
RESET = Path("sbin/factoryreset")
ALIASES = [Path("sbin/jffs2mark"), Path("sbin/jffs2reset")]
BACKUP = Path("usr/libexec/owrt-stock/sbin")
VERSION = "2026.05.23~16718b6e-r1"
VERSIONS = {name: VERSION[:-1] + str(n) for n, name in enumerate(
    ("fallback", "native-only", "rollback", "split", "shared", "matched"), 940)}


def closure(root):
    """Refuse unexpected consumers even if their packages lack a DSO edge."""
    meta, owned = record(root, "fstools")
    require((meta["V"], meta["p"], meta["D"]) ==
            (VERSION, "fstools-any", "libc ubi-utils ubox"), "unknown provider")
    require(set(owned) == {MOUNT, RESET, DSO, *ALIASES, Path("lib/apk/packages/fstools.list")},
            "fstools payload changed")
    consumers = []
    matches = set()
    elf = 0
    for p in root.rglob("*"):
        path = p.relative_to(root)
        if p.is_symlink():
            require("libfstools" not in os.readlink(p), "unexpected library alias")
            continue
        if not p.is_file():
            continue
        data = p.read_bytes()
        if data.startswith(b"\x7fELF"):
            elf += 1
            dynamic = sp.check_output(["readelf", "-dW", p], stderr=sp.DEVNULL)
            if any(b"(NEEDED)" in row and b"[libfstools.so]" in row for row in dynamic.splitlines()):
                consumers.append(path)
        # Also inspect literal dlopen/dlsym names and scripts, even if not
        # linked against the DSO. This cannot exclude generated plugin names.
        if any(s in data for s in (b"libfstools", b"volume_find", b"fs_state_set",
                                    b"overlay_delete", b"mount_overlay")):
            matches.add(path)
    require(set(consumers) == {MOUNT, RESET}, f"unexpected DSO consumers: {consumers}")
    comment = Path("lib/upgrade/emmc.sh")
    require(all(line.lstrip().startswith("#") for line in (root / comment).read_text().splitlines()
                if "libfstools" in line), "executable upgrade reference")
    require(matches <= {DSO, MOUNT, RESET, Path("lib/apk/db/installed"),
                        Path("lib/apk/packages/fstools.list"), comment}, "unexpected indirect consumer")
    return {"elf_files": elf, "needed": sorted(map(str, consumers)), "literals": sorted(map(str, matches))}


def native(elf, target):
    require(elf.is_file() and not elf.is_symlink(), "not a regular ELF")
    require(b"AArch64" in sp.check_output(["readelf", "-hW", elf]) and
            b"INTERP" not in sp.check_output(["readelf", "-lW", elf]) and
            b"NEEDED" not in sp.check_output(["readelf", "-dW", elf]),
            "self-contained AArch64 SDK executable required")
    shutil.copyfile(elf, target)
    target.chmod(0o755)


def build(stock, host, release, out, mode):
    """Keep package ownership and hooks even in Rust-only. No payload from
    an overlay, cross-package symlink, public feed or currently running root."""
    require(not out.resolve().is_relative_to(stock.resolve()), "immutable stock root")
    closure(stock)
    version = VERSIONS[mode]
    out.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(dir=out) as folder:
        files = Path(folder) / "fstools"
        legacy = mode in ("fallback", "rollback")
        metadata = copy_payload(stock, files, "fstools", () if legacy else (DSO,))
        if mode != "rollback":
            metadata["L"] += " AND (MIT OR Apache-2.0)"
            if legacy:
                (files / BACKUP).mkdir(parents=True)
                for path in (MOUNT, RESET, *ALIASES):
                    shutil.copy2(stock / path, files / BACKUP / path.name, follow_symlinks=False)
                write_list(files, "fstools", add=[BACKUP / p.name for p in (MOUNT, RESET, *ALIASES)])
            else:
                write_list(files, "fstools", remove=[DSO])
            if mode == "split":
                for path in (MOUNT, RESET):
                    native(release / path.name, files / path)
            else:
                native(release / ("shared" if mode == "shared" else "fstools-rs"), files / MOUNT)
                (files / RESET).unlink()
                os.link(files / MOUNT, files / RESET)
        return package(stock, host, files, out, metadata, version, EPOCH, lifecycle=VERSION)

CONTROL_VERSIONS = {"matched": "0.4.1-r943", "shared": "0.4.1-r944"}


def control(stock, host, release, out, mode):
    """Match the UCI and fstools builds, without cross-package hardlinks.
    These two layouts are cost experiments, not selectable deployments.
    """
    version = CONTROL_VERSIONS[mode]
    binary = release / ("uci" if mode == "matched" else "shared")
    out.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(dir=out) as folder:
        files = Path(folder) / CONTROL
        metadata = copy_payload(stock, files, CONTROL)
        native(binary, files / UCI)
        manifest = files / META / "rust.sha256"
        info = files / META / "release.json"
        identity = json.loads(info.read_text())
        component = identity["components"]["uci"]
        previous = component["rust_sha256"]
        require(manifest.read_text().count(previous) == 1, "unexpected manifest")
        manifest.write_text(manifest.read_text().replace(previous, digest(binary)))
        component.update(rust_sha256=digest(binary), rust_bytes=binary.stat().st_size)
        identity.update(version=version, fstools_trial=mode)
        info.write_text(json.dumps(identity, indent=2, ensure_ascii=False) + "\n")
        return package(stock, host, files, out, metadata, version, EPOCH)


if __name__ == "__main__":
    if len(sys.argv) != 4 or sys.argv[1] not in ("fallback", "native-only", "rollback"):
        raise SystemExit("usage: fstools_profile.py fallback|native-only|rollback RELEASE NEW_OUTPUT")
    # The exported interface, like the image tests, accepts only the entire
    # published tree. Package/version checks alone cannot exclude plugins.
    sys.path.insert(0, str(ROOT / "tools/validation"))
    from images import reference
    stock = Path(os.environ["STOCK_ROOT"])
    reference(stock)
    archive = build(stock, Path(os.environ["STAGING_DIR_HOST"]),
                    Path(sys.argv[2]).resolve(), Path(sys.argv[3]).resolve(), sys.argv[1])
    print(archive.name, digest(archive))
