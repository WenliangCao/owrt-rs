"""Build local image candidates from the pinned root. Never install on a
device. ubox remains its own package and owns both of its executable names."""
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "validation"))
from apk_profile import (BACKUP, CLI, CONTROL, DSO, EPOCH, META, SELECTOR, STOCK_VERSION, UBOX, UCI,
                         closure, copy_payload, digest, package, record, require, selector, write_list)

MODULE = Path("sbin/kmodloader")
ORIGINAL = BACKUP.with_name("kmodloader")
SWITCH = SELECTOR.with_name("owrt-select-kmodloader")
REQUIRED = ("libubox.so.20260213", "libgcc_s.so.1", "libc.so")
PROFILES = {
    # Never publish these local versions or let apk select them from a feed.
    "baseline": ("0.4.1-r910", STOCK_VERSION),
    "fallback": ("0.4.1-r911", "2025.10.30~6f78fa49-r911"),
    "native-only": ("0.4.1-r912", "2025.10.30~6f78fa49-r912"),
    "standalone": ("0.4.1-r913", "2025.10.30~6f78fa49-r913"),
}


def static_elf(path):
    require(not path.is_symlink() and path.is_file(), "not a regular input binary")
    require(b"AArch64" in sp.check_output(["readelf", "-h", path]) and
            b"INTERP" not in sp.check_output(["readelf", "-l", path]), "static SDK AArch64 ELF required")
    return path


def build(root, host, release, output, mode, base):
    """No cross-package symlinks or misplaced alternatives. The enabled
    profiles deliberately pay for two independent APK payloads. SquashFS
    deduplicates identical content; it is not an inode/ownership contract."""
    require(root.resolve() not in output.resolve().parents and root.resolve() != output.resolve(),
            "never write inside the reference")
    control_ver, ubox_ver = PROFILES[mode]
    version, _ = record(root, UBOX)
    require(version["V"] == STOCK_VERSION and version["p"] == "ubox-any", "unexpected ubox provider")
    split = mode == "standalone"
    fallback = mode == "fallback"
    enabled = mode != "baseline"
    if enabled and not fallback:
        closure(root)
    uci = static_elf(release / ("validation" if split else "kmodloader" if enabled else "baseline"))
    loader = static_elf(release / "standalone") if split else uci
    output.mkdir(parents=True, exist_ok=False)
    archives = []
    with tempfile.TemporaryDirectory(dir=output) as temp:
        files = Path(temp) / "control"
        control = copy_payload(root, files, CONTROL)
        info = files / META / "release.json"
        identity = json.loads(info.read_text())
        identity.update(version=control_ver, module_profile=mode, module_base=base)
        component = identity["components"]["uci"]
        manifest = files / META / "rust.sha256"
        checksums = manifest.read_text().replace(component["rust_sha256"], digest(uci))
        component.update(rust_sha256=digest(uci), rust_bytes=uci.stat().st_size)
        shutil.copyfile(uci, files / UCI)
        (files / UCI).chmod(0o755)
        if enabled:
            # Do not move either command into a second package. A removal of
            # the optional control package must not strand early init.
            payload = Path(temp) / UBOX
            meta = copy_payload(root, payload, UBOX, () if fallback else (DSO,))
            meta["L"] += " AND (MIT OR Apache-2.0)"
            shutil.copyfile(uci, payload / CLI)
            (payload / CLI).chmod(0o755)
            if split:
                shutil.copyfile(loader, payload / MODULE)
                (payload / MODULE).chmod(0o755)
            else:
                (payload / MODULE).unlink()
                os.link(payload / CLI, payload / MODULE)
            for name, path in (("validation", CLI), ("kmodloader", MODULE)):
                elf = digest(payload / path)
                checksums += f"{elf}  /{path}\n"
                identity[name] = {"owner": UBOX, "path": f"/{path}", "sha256": elf}
            if fallback:
                (payload / BACKUP).parent.mkdir(exist_ok=True, parents=True)
                (payload / SELECTOR).parent.mkdir(exist_ok=True, parents=True)
                selector(payload, root, digest(uci))
                selector(payload, root, digest(loader), live=MODULE, backup=ORIGINAL,
                         action=SWITCH, providers=REQUIRED, label="kmodloader")
                for name, source, copy, action in (("validation", CLI, BACKUP, SELECTOR),
                                                   ("kmodloader", MODULE, ORIGINAL, SWITCH)):
                    shutil.copy2(root / source, payload / copy)
                    identity[name].update(backup=f"/{copy}", backup_sha256=digest(root / source),
                                          selector=f"/{action}", selector_sha256=digest(payload / action))
                write_list(payload, UBOX, add=[BACKUP, ORIGINAL, SELECTOR, SWITCH])
                identity["recovery"] = ("Select stock kmodloader and validation before owrt-recover-c. "
                                        "Overlay selection cannot change pre-overlay boot.")
            else:
                # The CLI/DSO edges are gone. Keep libc and the ubus tooling
                # contract, including all providers still used in this image.
                obsolete = {"libubox20260213", "libubus20251202", "libuci20250120"}
                meta["D"] = " ".join(dep for dep in meta["D"].split() if dep not in obsolete)
                write_list(payload, UBOX, remove=[DSO])
                identity["recovery"] = "Comparison only: no local ubox rollback."
            identity["ubox_version"] = ubox_ver
            control["D"] += f" ubox={ubox_ver}"
            archives.append(package(root, host, payload, output, meta, ubox_ver, EPOCH))
        manifest.write_text(checksums)
        info.write_text(json.dumps(identity, indent=2, ensure_ascii=False) + "\n")
        archives.append(package(root, host, files, output, control, control_ver, EPOCH))
    return archives
