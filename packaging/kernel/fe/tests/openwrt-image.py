#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Exercise the actual SDK resolver, SquashFS and sysupgrade container offline.

Only private disposable trees; no package scripts, mounting, device I/O, output
images or signature keys. The H and V userspace bytes come from public releases.
"""
import argparse
import base64
import contextlib
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import stat
import subprocess as sp
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
PAIR = runpy.run_path(str(HERE / "openwrt-pair.py"))
CHECK = PAIR["helpers"]
sha, require, output = CHECK["sha"], CHECK["require"], CHECK["output"]
HOST = Path(os.environ.get("SDK", ".")).resolve() / "staging_dir/host/bin"
BOARD = "xiaomi_mi-router-ax3000t"
WORLD = "etc/apk/world"
DB = "lib/apk/db/installed"
SCRIPTS = "lib/apk/db/scripts.tar.gz"
ABI = "f0a7348f9cb959e1bf4d0447669b031e"
STOCK = "kernel=6.12.112~" + ABI + "-r1"
FIRMWARE = {"mt7981-wo-firmware", "eip197-mini-firmware"}


def inventory(root):
    result = {}
    for path in root.rglob("*"):
        mode = path.lstat().st_mode
        if stat.S_ISLNK(mode):
            item = os.readlink(path)
        elif stat.S_ISREG(mode):
            item = sha(path)
        else:
            require(stat.S_ISDIR(mode), "unexpected special file")
            item = ""
        result[path.relative_to(root).as_posix()] = (mode, item)
    return result


def unpack(rootfs, root):
    # Recreate the console by pseudo definition only when compressing, never
    # create a host device. Both public references have all-root ownership.
    listing = output(HOST / "unsquashfs4", "-lln", rootfs).splitlines()
    special = [line.split() for line in listing if line[0] not in "-dl"]
    require(len(special) == 1 and special[0][:4] == ["crw-------", "0/0", "5,", "1"]
            and special[0][-1] == "squashfs-root/dev/console", "console node")
    require(all(line.split()[1] == "0/0" for line in listing), "image ownership")
    output(HOST / "unsquashfs4", "-strict-errors", "-processors", "1",
           "-d", root, "-excludes", rootfs, "dev/console")


def repo(tree, firmware, directory, *, optional=False):
    mode = "m" if optional else "y"
    pattern = rf"^CONFIG_PACKAGE_(kmod-[^=]+)={mode}$"
    wanted = set(re.findall(pattern, (tree / ".config").read_text(), re.M))
    if not optional:
        wanted.update(FIRMWARE | {"kernel"})
    source = {}
    for arm in tree, firmware:
        for path in sorted((arm / "bin").rglob("*.apk")):
            data = CHECK["read_apk"](path)
            name = data["info"]["name"]
            if name in wanted:
                require(name not in source, "duplicate package " + name)
                source[name] = data
                shutil.copyfile(path, directory / path.name)
    require(source.keys() == wanted, "incomplete local packages")
    # Only feed the private verified source-build outputs to mkndx and add.
    # Do not change trust policy on the host or in either target root.
    sp.run([HOST / "apk", "--no-network", "--no-cache", "--allow-untrusted", "mkndx",
            "-o", "packages.adb", *sorted(p.name for p in directory.glob("*.apk"))],
           cwd=directory, check=True, stdout=sp.DEVNULL)
    index = directory / "packages.adb"
    entries = {p["name"]: p for p in CHECK["read_apk"](index)["packages"]}
    require(entries.keys() == wanted, "local index")
    return index, entries, source


def installed(apk):
    rows = json.loads(output(*apk, "query", "--installed", "--fields",
                             "name,version,depends,contents,provides", "--format", "json", "*"))
    return {p["name"]: p for p in rows}


def scripts(root):
    with tarfile.open(root / SCRIPTS) as archive:
        return {p.name: archive.extractfile(p).read() for p in archive}


def verify_db(root, apk, before, entries, source, original_scripts):
    after = installed(apk)
    require(before.keys() | source.keys() == after.keys(), "package set changed")
    for p in before.keys() - source.keys():
        require(before[p] == after[p], "unrelated package changed: " + p)
    # The installed DB records a truncated package index hash, not the
    # info.hashes field in the unindexed individual .apk.
    records = re.findall(r"^C:Q1([^\n]+)\nP:([^\n]+)$", (root / DB).read_text(), re.M)
    hashes = {p: base64.b64decode(h, validate=True).hex() for h, p in records}
    replaced = tuple(f"{name}-{before[name]['version']}.X1" for name in source if name in before)
    wanted = {k: v for k, v in original_scripts.items() if not k.startswith(replaced)}
    files = set()
    for name, data in source.items():
        row, expected = after[name], data["info"]
        require(hashes[name] == entries[name]["hashes"][:40], "wrong installed ID: " + name)
        require(row["version"] == expected["version"], "wrong version: " + name)
        for field in ("depends", "provides"):
            require(sorted(row.get(field, [])) == sorted(expected.get(field, [])), name + " " + field)
        paths = {p.as_posix() for p in CHECK["packaged_files"](root, data["paths"], name)}
        require(paths == set(row["contents"]) and not (files & paths), name + " ownership")
        files.update(paths)
        prefix = f"{name}-{row['version']}.X1{hashes[name]}."
        wanted.update((prefix + kind, text.encode()) for kind, text in data.get("scripts", {}).items())
    require(scripts(root) == wanted, "APK scripts changed or dropped")
    return files, len(wanted) - len(original_scripts)


CONTROL = "owrt-control-plane"
CONTROL_LIST = "lib/apk/packages/" + CONTROL + ".list"
CONTROL_INFO = "usr/share/" + CONTROL + "/release.json"
MT76 = "lib/modules/6.12.112/mt76.ko"
CORE = "kmod-mt76-core"


def handoff(root, apk):
    """Retire only v0.4.1's redundant module override in this disposable copy.

    Both builds already apply 910 before packaging kmod-mt76-core. A normal
    kmod transaction alone cannot change a file owned by the priority-100
    release bundle. Rebuild that bundle first, under a distinct lab version.
    """
    fields = "name,version,arch,description,url,license,origin,depends,replaces,replaces-priority"
    query = [*apk, "query", "--installed", "--fields", fields, "--format", "json", CONTROL]
    info, = json.loads(output(*query))
    require(info["version"] == "0.4.1-r1" and info["replaces-priority"] == 100, "V owner")
    manifest = json.loads((root / CONTROL_INFO).read_text())
    old = manifest["kernel_module_overrides"].pop(MT76)
    require(not manifest["kernel_module_overrides"] and old["stock_package"] == CORE
            and sha(root / MT76) == old["replacement_sha256"], "V module override")
    require(sha(HERE.parents[3] / old["patch"]) == old["patch_sha256"], "mt76 patch")
    info["replaces"].remove(CORE)
    manifest["stock_packages"].pop(CORE)
    info["version"] = manifest["version"] = "0.4.1_p134-r0"
    # Retain the exact dependency on mt76, the control-plane payload and
    # recovery material. Only file ownership and its two inventories change.
    manifest["rehearsal"] = "offline FE package test; userspace from v0.4.1"
    files = (root / CONTROL_LIST).read_text().splitlines()
    files.remove("/" + MT76)
    payload = root.parent / "control"
    for item in files:
        dest = payload / item[1:]
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(root / item[1:], dest, follow_symlinks=False)
    (payload / CONTROL_LIST).parent.mkdir(parents=True, exist_ok=True)
    (payload / CONTROL_LIST).write_text("\n".join(files) + "\n")
    (payload / CONTROL_INFO).write_text(json.dumps(manifest, indent=2) + "\n")
    epoch = int(os.environ["SOURCE_DATE_EPOCH"])
    for path in [payload, *payload.rglob("*")]:
        os.utime(path, (epoch, epoch), follow_symlinks=False)
    package = root.parent / f"{CONTROL}-{info['version']}.apk"
    cmd = [HOST / "apk", "--no-network", "mkpkg", "--files", payload, "--output", package]
    for key, value in info.items():
        cmd.extend(["--info", key + ":" + (" ".join(value) if isinstance(value, list) else str(value))])
    output(HOST / "fakeroot", *cmd)
    data = CHECK["read_apk"](package)
    CHECK["packaged_files"](payload, data["paths"], CONTROL)
    for row in data["paths"]:
        for node in [row, *row.get("files", [])]:
            require(node["acl"]["user"] == node["acl"]["group"] == "root", "V APK ownership")
    old_world = (root / WORLD).read_text().splitlines()
    output(*apk, "--no-scripts", "--no-commit-hooks", "--allow-untrusted", "--no-root-tmpfs",
           "add", "--usermode", package)
    new_world = (root / WORLD).read_text().splitlines()
    old_pin, = [p for p in old_world if p.startswith(CONTROL + "><Q1")]
    digest = bytes.fromhex(data["info"]["hashes"])
    old_world[old_world.index(old_pin)] = CONTROL + "><Q1" + base64.b64encode(digest).decode()
    require(new_world == old_world and json.loads(output(*query)) == [info], "V package handoff")
    CHECK["packaged_files"](root, data["paths"], CONTROL)
    return sha(package)


def apk_root(root):
    return [HOST / "apk", "--root", root, "--no-network", "--no-cache",
            "--repositories-file", "/dev/null", "--no-logfile"]


def extend(root, index, entries, source):
    """Test future optional kmod installs on the readback copy, not the image."""
    apk = apk_root(root)
    before, initial, saved = installed(apk), inventory(root), scripts(root)
    world = (root / WORLD).read_text().splitlines()
    require(source.keys().isdisjoint(before), "optional kmod already installed")
    # Ask for leaves only. The solver has the installed kernel and the
    # optional packages, no replacement kernel or preinstalled kmods.
    deps = {d for p in source.values() for d in p["info"]["depends"]}
    leaves = source.keys() - deps
    output(*apk, "--repository", index, "--no-scripts", "--no-commit-hooks",
           "--allow-untrusted", "--no-root-tmpfs", "add", "--usermode", *sorted(leaves))
    new_world = (root / WORLD).read_text().splitlines()
    require(sorted(new_world) == sorted(world + list(leaves)), "optional world")
    owned, extra = verify_db(root, apk, before, entries, source, saved)
    final = inventory(root)
    require(owned.isdisjoint(initial), "optional install changed ownership")
    require(all(final.get(k) == v for k, v in initial.items() if k not in (DB, SCRIPTS, WORLD)),
            "existing payload changed by optional install")
    added = {k for k in final.keys() - initial.keys() if not stat.S_ISDIR(final[k][0])}
    require(added == owned, "optional package files")
    digest = hashlib.sha256(json.dumps({p: final[p] for p in owned}, sort_keys=True).encode()).hexdigest()
    return dict(explicit=len(leaves), verified=len(source), owned_files=len(owned),
                additional_script_records=extra, payload_sha256=digest)


def replace(root, index, entries, source):
    apk = apk_root(root)
    initial = inventory(root)
    original, original_scripts = installed(apk), scripts(root)
    require(source.keys() <= original.keys(), "preinstalled package missing")
    control = handoff(root, apk) if CONTROL in original else None
    world = (root / WORLD).read_text().splitlines()
    require(world.count(STOCK) == 1, "original kernel constraint")
    version = entries["kernel"]["version"]
    world[world.index(STOCK)] = "kernel=" + version
    # Request only the original explicit world entries. Transitive kmods
    # must resolve automatically; adding every .apk directly would pin them.
    requests = [item for item in world if item.split("=")[0] in entries]
    before = installed(apk) if control else original
    require(before.keys() == original.keys() and
            all(before[p] == original[p] for p in before if p != CONTROL), "unrelated ownership")
    output(*apk, "--repository", index, "--no-scripts", "--no-commit-hooks",
           "--allow-untrusted", "--no-root-tmpfs", "add", "--usermode", "--force-reinstall", *requests)
    require((root / WORLD).read_text().splitlines() == world, "unexpected world change")
    owned, extra_scripts = verify_db(root, apk, before, entries, source, original_scripts)
    final = inventory(root)
    require(initial.keys() == final.keys(), "rootfs path set changed")
    owners = [p for p, row in installed(apk).items() if MT76 in row.get("contents", [])]
    require(owners == [CORE], "mt76 must have one matching kmod owner")
    changed = {p for p in initial if initial[p] != final[p]}
    extra = changed - owned - {DB, SCRIPTS, WORLD}
    if control:
        extra -= {CONTROL_LIST, CONTROL_INFO}
    require(not extra, "non-package changes: " + repr(extra))
    require(all(initial[p][0] == final[p][0] for p in initial), "mode changed")
    # Do not pretend there is a public matching kmod feed for this lab build.
    feeds = (root / "etc/apk/repositories.d/distfeeds.list").read_text()
    require("/kmods/6.12.112-1-" + ABI + "/" in feeds, "unexpected external feed")
    stable = {p: v for p, v in final.items() if p not in (DB, SCRIPTS, WORLD)}
    digest = hashlib.sha256(json.dumps(stable, sort_keys=True).encode()).hexdigest()
    return final, dict(installed=len(before), explicit=len(requests), verified=len(source),
                       owned_files=len(owned), changed_payloads=len(changed & owned),
                       additional_script_records=extra_scripts, mt76_owner=owners[0],
                       lab_control_apk_sha256=control,
                       payload_sha256=digest, public_kmod_feed_matches=False)


def member(path, name):
    with tarfile.open(path) as archive:
        return archive.extractfile(f"sysupgrade-{BOARD}/{name}").read()


def assemble(tree, fit, reference, work, packages, optional):
    root, base = work / "root", work / "base.sq"
    base.write_bytes(member(reference, "root"))
    unpack(base, root)
    epoch = output(HOST / "unsquashfs4", "-fstime", base).strip()
    os.environ.update(SOURCE_DATE_EPOCH=epoch, TOPDIR=str(tree))
    final, report = replace(root, *packages)
    sq, image = work / "candidate.sq", work / "temporary.bin"
    output(HOST / "mksquashfs4", root, sq, "-nopad", "-noappend", "-root-owned",
           "-comp", "xz", "-Xpreset", "9", "-Xe", "-Xlc", "0", "-Xlp", "2", "-Xpb", "2",
           "-b", "256k", "-no-xattrs", "-processors", "1", "-block-readers", "1",
           "-small-readers", "1", "-p", "dev/console C 1792273538 600 0 0 5 1")
    output("sh", tree / "scripts/sysupgrade-tar.sh", "--board", BOARD, "--kernel", fit,
           "--rootfs", sq, image)
    meta = work / "metadata.json"
    output(HOST / "fwtool", "-i", meta, reference)
    output(HOST / "fwtool", "-I", meta, image)
    output(HOST / "fwtool", "-i", work / "readback.json", image)
    require(meta.read_bytes() == (work / "readback.json").read_bytes(), "fwtool metadata")
    require(member(image, "CONTROL") == member(reference, "CONTROL"), "board marker")
    require(member(image, "kernel") == fit.read_bytes(), "final kernel")
    payload = member(image, "root")
    require(payload == sq.read_bytes() + bytes(-sq.stat().st_size % 1024), "rootfs padding")
    readback = work / "roundtrip.sq"
    readback.write_bytes(payload)
    unpack(readback, work / "readback")
    require(inventory(work / "readback") == final, "SquashFS readback")
    report.update(optional=extend(work / "readback", *optional),
                  rootfs=sq.stat().st_size, rootfs_sha256=sha(sq), sysupgrade=image.stat().st_size,
                  sysupgrade_sha256=sha(image), fit_sha256=sha(fit), records=len(final))
    return report


def record(args):
    require(os.environ.get("SDK"), "export SDK for image assembly")
    tree, firmware = args.tree.resolve(), args.firmware.resolve()
    os.environ.update(LC_ALL="C", TZ="UTC", STAGING_DIR_HOST=str(HOST.parent),
                      PATH=str(HOST) + ":" + os.environ["PATH"])
    os.umask(0o022)
    require((tree / ".config").read_bytes() == (firmware / ".config").read_bytes(), "firmware profile")
    for name, expected in {
        "sysupgrade-tar.sh": "5b076060e0bd727e965fbe118186c6975dcb1a835248adaaf280d34f00b49e3d",
        "functions.sh": "aa2cdad8dfc93adef84932242e2693db4ad8e1b449b0345b6fe1c99dbbb928cc",
    }.items():
        require(sha(tree / "scripts" / name) == expected, "packaging tool: " + name)
    if args.mode == "rust":
        require((tree / "target/linux/mediatek/owrt-fe/MANIFEST").read_bytes() == PAIR["manifest"](),
                "unexpected FE revision")
    # Check source identity, FIT, public image hashes and both sets of APK
    # payloads before creating the unsigned, private local-only index.
    with contextlib.redirect_stdout(sys.stderr), tempfile.TemporaryDirectory() as work:
        CHECK["check"](tree, args.mode, Path(work))
    with contextlib.redirect_stdout(sys.stderr), tempfile.TemporaryDirectory() as work:
        CHECK["firmware"](firmware, Path(work))
    fit = tree / "build_dir/target-aarch64_cortex-a53_musl/linux-mediatek_filogic" / PAIR["FIT"]
    report = {}
    with tempfile.TemporaryDirectory() as packages, tempfile.TemporaryDirectory() as modules:
        local = repo(tree, firmware, Path(packages))
        optional = repo(tree, firmware, Path(modules), optional=True)
        for key, var in (("H", "FE_IMAGE"), ("V", "FE_V_IMAGE")):
            with tempfile.TemporaryDirectory() as work:
                report[key] = assemble(tree, fit, Path(os.environ[var]).resolve(), Path(work),
                                       local, optional)
    return {args.mode: report}


def compare(args):
    kernels = json.loads(args.kernels.read_text())
    c = json.loads(args.c.read_text())["c"]
    rust = json.loads(args.rust.read_text())["rust"]
    sizes = {"rootfs", "sysupgrade"}
    artifacts = sizes | {"rootfs_sha256", "sysupgrade_sha256", "fit_sha256"}
    result = {}
    for key in ("H", "V"):
        a, b = c[key], rust[key]
        for mode, row in (("c", a), ("rust", b)):
            require(row["fit_sha256"] == kernels[mode]["fit_sha256"], key + " wrong FIT")
            require(row["verified"] == kernels["same"]["installed_packages"] + 3, "package count")
            require(row["optional"]["verified"] == kernels["same"]["optional_packages"],
                    "optional package count")
        require(a.keys() == b.keys(), key + " record mismatch")
        shared = a.keys() - artifacts
        require(all(a[p] == b[p] for p in shared), key + " rootfs payload mismatch")
        result[key] = {"same": {p: a[p] for p in shared}, "c": {p: a[p] for p in artifacts},
                       "rust": {p: b[p] for p in artifacts},
                       "rust_minus_c_bytes": {p: b[p] - a[p] for p in sizes}}
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    capture = commands.add_parser("record")
    capture.add_argument("mode", choices=("c", "rust"))
    capture.add_argument("tree", type=Path)
    capture.add_argument("firmware", type=Path)
    pair = commands.add_parser("compare")
    pair.add_argument("kernels", type=Path)
    pair.add_argument("c", type=Path)
    pair.add_argument("rust", type=Path)
    args = parser.parse_args()
    result = record(args) if args.action == "record" else compare(args)
    print(json.dumps(result, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
