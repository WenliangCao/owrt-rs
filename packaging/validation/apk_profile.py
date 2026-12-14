#!/usr/bin/env python3
"""Build a pinned, opt-in native image package set; never install or deploy.

The two executable names are hard links, NOT symlinks. Replacing /sbin/uci
during recovery must not accidentally run the C uci CLI as validate_data.
"""
import base64
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess as sp
import tempfile
import tarfile

CONTROL = "owrt-control-plane"
UBOX = "ubox"
STOCK_VERSION = "2025.10.30~6f78fa49-r1"
SPLIT_VERSION = "2025.10.30~6f78fa49-r901"
VERSIONS = {"baseline": "0.4.1-r901", "fallback": "0.4.1-r902", "native-only": "0.4.1-r903"}
SCRIPTS = "68965f460d78f82cef4de06b168464a6a1897e647305e45df94ff510a58af407"
BASE = "6254af6a83417186080ee5703ff1077645548ad6"
EPOCH = 1797192260
DB = "a6cf1c5707cb60e1424244275b0248aff7469d1e972a624377e315fa7a5b36f0"
META = Path("usr/share/owrt-control-plane")
BACKUP = Path("usr/libexec/owrt-stock/sbin/validate_data")
SELECTOR = Path("usr/sbin/owrt-select-validation")
CLI = Path("sbin/validate_data")
UCI = Path("sbin/uci")
DSO = Path("lib/libvalidate.so")
PROVIDERS = ("libvalidate.so", "libuci.so.20250120", "libubox.so.20260213", "libgcc_s.so.1", "libc.so")
HERE = Path(__file__).resolve().parent


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def record(root, name):
    """The installed DB is signed indirectly by the pinned release image."""
    db = root / "lib/apk/db/installed"
    require(digest(db) == DB, "expected the unmodified v0.4.1 installed database")
    block, = [b for b in db.read_text().split("\n\n") if f"\nP:{name}\n" in b]
    headers, files = {}, []
    for line in block.splitlines():
        key, value = line.split(":", 1)
        if key == "F":
            folder = Path(value)
        elif key == "R":
            path = folder / value
        elif key == "Z":
            source = root / path
            require(source.parent.resolve().is_relative_to(root.resolve()), "unexpected path")
            data = os.readlink(source).encode() if source.is_symlink() else source.read_bytes()
            # This APK v3 DB stores SHA-256 truncated to 160 bits, including
            # literal link contents rather than the file each link resolves to.
            expected = "Q1" + base64.b64encode(hashlib.sha256(data).digest()[:20]).decode()
            require(value == expected, f"source drift: {path}")
            files.append(path)
        elif key not in ("a",):
            headers[key] = value
    return headers, files


def copy_payload(root, target, name, omit=()):
    headers, paths = record(root, name)
    for path in paths:
        if path in omit:
            continue
        dest = target / path
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(root / path, dest, follow_symlinks=False)
    return headers


def write_list(files, name, add=(), remove=()):
    listing = files / f"lib/apk/packages/{name}.list"
    lines = set(listing.read_text().splitlines())
    for path in remove:
        lines.remove("/" + str(path))
    lines.update("/" + str(p) for p in add)
    listing.write_text("".join(f"{line}\n" for line in sorted(lines)))


def package(root, host, files, out, meta, version, epoch, *, lifecycle=None):
    """Same owner, same untouched files and dependencies, new local build."""
    for path in [files, *files.rglob("*")]:
        original = root / path.relative_to(files)
        if not path.is_symlink() and path.is_dir() and original.is_dir():
            path.chmod(stat.S_IMODE(original.stat().st_mode))
        os.utime(path, (epoch, epoch), follow_symlinks=False)
    info = {"name": meta["P"], "version": version, "arch": meta["A"], "origin": meta["o"],
            "description": meta["T"] + " (offline validation candidate)", "license": meta["L"],
            "depends": meta["D"]}
    for key, name in (("r", "replaces"), ("q", "replaces-priority"), ("p", "provides"), ("U", "url")):
        if meta.get(key):
            info[name] = meta[key]
    apk = host / "bin/apk"
    output = out / f"{meta['P']}-{version}.apk"
    cmd = [host / "bin/fakeroot", "--", apk, "mkpkg", "--files", files, "--output", output]
    for key, value in info.items():
        cmd.extend(["--info", f"{key}:{value}"])
    if meta["P"] == UBOX or lifecycle is not None:
        source_version = STOCK_VERSION if lifecycle is None else lifecycle
        # Preserve the package lifecycle; do not execute any script here.
        scripts = root / "lib/apk/db/scripts.tar.gz"
        require(digest(scripts) == SCRIPTS, "unrecognized lifecycle scripts")
        with tarfile.open(scripts) as archive:
            for action in ("pre-deinstall", "post-upgrade"):
                entry, = [e for e in archive if e.name.startswith(f"{meta['P']}-{source_version}.")
                          and e.name.endswith("." + action)]
                target = files.parent / action
                target.write_bytes(archive.extractfile(entry).read())
                cmd.extend(["--script", f"{action}:{target}"])
    env = dict(os.environ, STAGING_DIR_HOST=str(host), SOURCE_DATE_EPOCH=str(epoch))
    sp.run(cmd, check=True, env=env)
    dump = sp.check_output([apk, "adbdump", output])
    require(dump.count(b"user: root") == dump.count(b"group: root") == dump.count(b"mode: ") > 0,
            "non-root archive ownership")
    return output


def selector(files, root, native_hash, *, live=CLI, backup=BACKUP, action=SELECTOR,
             providers=PROVIDERS, label="validation"):
    path = files / action
    source = (HERE / "owrt-select-validation.in").read_text()
    checks = []
    source = source.replace("@LIVE@", str(live)).replace("@BACKUP@", str(backup))
    source = source.replace("@SELECTOR@", action.name).replace("@LABEL@", label)
    for name in providers:
        pin = digest(root / "lib" / name)
        checks.append(f'[ "$(digest "$lib/{name}")" = "{pin}" ]')
    source = source.replace("@PROVIDERS@", "\n".join(checks))
    path.write_text(source.replace("@NATIVE@", native_hash).replace("@STOCK@", digest(root / live)))
    path.chmod(0o755)


def closure(root):
    """A closed-image check, not a proof about future plugin names."""
    exceptions = {CLI, DSO, Path("lib/apk/packages/ubox.list"), Path("lib/apk/db/installed")}
    matches = set()
    for path in root.rglob("*"):
        if path.is_symlink():
            require("libvalidate" not in os.readlink(path), "unexpected library alias")
            continue
        if not path.is_file():
            continue
        data = path.read_bytes()
        if b"libvalidate" in data or b"dt_parse" in data:
            matches.add(path.relative_to(root))
    scripts = root / "lib/apk/db/scripts.tar.gz"
    require(digest(scripts) == SCRIPTS, "unrecognized lifecycle scripts")
    with tarfile.open(scripts) as archive:
        for entry in archive:
            if entry.isfile():
                data = archive.extractfile(entry).read()
                require(b"libvalidate" not in data and b"dt_parse" not in data, "lifecycle dependency")
    require(matches == exceptions, f"unexpected libvalidate reference inventory: {matches}")
    return sorted(map(str, matches))


def build(root, host, binary, output, mode, epoch):
    """Build only from a separately verified public release and our own ELF."""
    require(mode in VERSIONS, "unknown validation profile")
    require(root.resolve() not in output.resolve().parents and root.resolve() != output.resolve(),
            "never write inside the reference tree")
    require(b"AArch64" in sp.check_output(["readelf", "-h", binary]) and
            b"INTERP" not in sp.check_output(["readelf", "-l", binary]), "static SDK AArch64 ELF required")
    require(not binary.is_symlink() and binary.is_file(), "not a regular input binary")
    record(root, UBOX)
    if mode == "native-only":
        closure(root)
    output.mkdir(parents=True, exist_ok=False)
    packages = []
    with tempfile.TemporaryDirectory(dir=output) as temp:
        files = Path(temp) / "control"
        control = copy_payload(root, files, CONTROL)
        version = VERSIONS[mode]
        release = files / META / "release.json"
        identity = json.loads(release.read_text())
        identity["version"] = version
        identity["validation_profile"] = mode
        # Do not claim that a local binary is its own qualified reference.
        # The release source and reference ELF pin stay as published.
        identity["validation_base"] = BASE
        info = identity["components"]["uci"]
        previous = info["rust_sha256"]
        replacement = digest(binary)
        info.update(rust_sha256=replacement, rust_bytes=binary.stat().st_size)
        rust = files / META / "rust.sha256"
        checksums = rust.read_text().replace(previous, replacement)
        shutil.copyfile(binary, files / UCI)
        (files / UCI).chmod(0o755)
        if mode != "baseline":
            os.link(files / UCI, files / CLI)
            checksums += f"{replacement}  /{CLI}\n"
            entries = [CLI]
            metadata = {"path": f"/{CLI}", "shared_elf": f"/{UCI}", "sha256": replacement}
            if mode == "fallback":
                shutil.copy2(root / CLI, files / BACKUP)
                selector(files, root, replacement)
                metadata.update(backup=f"/{BACKUP}", backup_sha256=digest(root / CLI),
                                selector=f"/{SELECTOR}", selector_sha256=digest(files / SELECTOR))
                entries.extend([BACKUP, SELECTOR])
                control["r"] += " ubox"
                requires = STOCK_VERSION
                identity["recovery"] = "Select stock validation before owrt-recover-c; then reboot separately."
            else:
                # Keep the original loader, alternatives and configuration
                # under the original ubox owner. Never remove the whole package.
                minimal = Path(temp) / UBOX
                meta = copy_payload(root, minimal, UBOX, (CLI, DSO))
                # Neither kmodloader nor its alternatives link libuci. Seven
                # other packages still need it; do not remove its provider.
                meta["D"] = " ".join(dep for dep in meta["D"].split() if dep != "libuci20250120")
                write_list(minimal, UBOX, remove=[CLI, DSO])
                packages.append(package(root, host, minimal, output, meta, SPLIT_VERSION, epoch))
                requires = SPLIT_VERSION
                identity["recovery"] = "Laboratory only; no local C validation rollback."
            identity["validation"] = metadata
            control["D"] += f" ubox={requires}"
            identity["stock_packages"]["ubox"] = {"name": UBOX, "version": requires, "license": "GPL-2.0"}
            write_list(files, CONTROL, add=entries)
        rust.write_text(checksums)
        release.write_text(json.dumps(identity, indent=2, ensure_ascii=False) + "\n")
        packages.append(package(root, host, files, output, control, version, epoch))
    return packages
