#!/usr/bin/env python3
"""Build comparable offline root filesystems. No service, flash, hook or device."""
import argparse
import json
from pathlib import Path
import re
import runpy
import shutil
import subprocess as sp
import sys
import tempfile

from package import (ARCH, COPY, ENTRY, HERE, NATIVE, PKG, SELECT, STOCK, VERSION,
                     offline, package, require, sha)

sys.path.insert(0, str(HERE.parent / "cgi-io"))
CHECK = runpy.run_path(str(HERE.parent / "cgi-io/check.py"))
sys.path.pop(0)
squash = CHECK["squash"]
packages = CHECK["packages"]
TOOLS = {".apk.bin": CHECK["SDK_APK"], ".mksquashfs4.bin": CHECK["SDK_MK"],
         ".unsquashfs4.bin": "8fe5be65cb1b994ac4d837e063e6f59204110aa89380dcf728d7bdd5bdf74ec0"}


def transact(apk, root, verb, arg):
    opts = ["--arch", ARCH, "--sync=no", "--no-logfile", "--no-scripts", "--allow-untrusted"]
    if verb == "add":
        opts += ["--usermode", "--initdb"]
    return offline(apk, root, *opts, verb, arg)


def inspect(root, apk):
    fields = "name,version,depends"
    query = offline(apk, root, "query", "--installed", "--fields", fields, "--format", "json", "*")
    info = {entry["name"]: entry for entry in json.loads(query)}
    require(info["procd-ujail"]["version"] == VERSION, "unexpected procd-ujail package")
    reverse = {}
    for dep in ["procd-ujail", *info["procd-ujail"]["depends"]]:
        reverse[dep] = sorted(d for d, meta in info.items() if any(
            re.split("[~=<>]", key)[0] == dep for key in meta.get("depends", [])))
    require(not reverse["procd-ujail"], "unexpected explicit package consumer")
    needed = {}
    mentions = []
    regular = [p for p in root.rglob("*") if not p.is_symlink() and p.is_file()]
    for path in regular:
        data = path.read_bytes()
        if data.startswith(b"\x7fELF"):
            dynamic = sp.check_output(["readelf", "-d", path], text=True, stderr=sp.DEVNULL)
            needed[str(path.relative_to(root))] = sorted(re.findall(
                r"\(NEEDED\).*?\[(.*?)\]", dynamic))
        if b"ujail" in data or b"procd_add_jail" in data:
            mentions.append(str(path.relative_to(root)))
    return {"package_consumers": {k: len(v) for k, v in reverse.items()},
            "original": info["procd-ujail"],
            "elf_count": len(needed), "other_needed": {
                lib: sum(lib in deps for path, deps in needed.items() if path != ENTRY)
                for lib in needed[ENTRY]
            }, "mentions": sorted(mentions)}


def compare(host, image, builds, out, work):
    for name, digest in TOOLS.items():
        require(sha(host / "bin" / name) == digest, f"wrong SDK host binary: {name}")
    require(sha(image) == CHECK["ROOT_SHA"], "expected v0.4.1 release root")
    out.mkdir(parents=True, exist_ok=True)
    apk = host / "bin/apk"
    mk = host / "bin/mksquashfs4"
    root = work / "root"
    sp.check_output([host / "bin/unsquashfs4", "-strict-errors", "-processors", "1",
                     "-d", root, "-excludes", image, "dev/console"])
    for name in [ENTRY, NATIVE, SELECT, COPY, "sbin/procd", "sbin/sysupgrade"]:
        f = root / name
        require(f.resolve().is_relative_to(root) and not f.is_symlink(), name)
    expected = packages(root)
    require(len(expected) == 165 and PKG not in expected, "wrong package inventory")
    initial = {f: sha(root / f) for f in ["sbin/procd", "sbin/sysupgrade"]}
    result = {"inventory": inspect(root, apk), "release": sha(image), "profiles": {}, "elf": {}}
    profiles = result["profiles"]

    def snapshot(key, tree):
        # Only the length and digest survive this disposable comparison.
        # Release each temporary image before building the next profile.
        image_path = work / (key + ".sq")
        packed = squash(mk, tree, image_path)
        image_path.unlink()
        profiles[key] = {**packed, "packages": len(packages(tree)), "entry": sha(tree / ENTRY)}
        print(key, profiles[key]["bytes"], file=sys.stderr, flush=True)

    def report(key, path):
        result["elf"][key] = {"bytes": path.stat().st_size, "sha256": sha(path),
                              "sections": None if key == "C" else CHECK["sections"](path)}

    require(sha(root / ENTRY) == STOCK, "wrong original jail")
    report("C", root / ENTRY)
    native = builds / "native"
    report("native", native)
    snapshot("baseline", root)
    fallback = package(host, root, native, out)
    rust = package(host, root, native, work, experiment=True)
    result["fallback_apk"] = {"bytes": fallback.stat().st_size, "sha256": sha(fallback)}
    result["control_apk"] = {"bytes": rust.stat().st_size, "sha256": sha(rust)}
    control = work / "dry"
    control.write_text("#!/bin/sh\nwget || :\nexit 0\n")
    control.chmod(0o700)
    for verb, arg in [("add", fallback), ("del", PKG)]:
        try:
            transact(control, root, verb, arg)
        except ValueError as err:
            require(str(err) == "apk attempted a repository download", "wrong offline guard")
        else:
            raise ValueError(f"{verb} missed an attempted download")
    temp = work / "experiment"
    shutil.copytree(root, temp, symlinks=True)
    # No target is touched between deletion and replacement except in a
    # never-booted scratch copy. Never use these steps for a live migration.
    transact(apk, temp, "del", "procd-ujail")
    require(packages(temp) == expected - {"procd-ujail"} and not (temp / ENTRY).exists(),
            "control deletion changed unrelated packages")
    transact(apk, temp, "add", rust)
    require(packages(temp) == (expected - {"procd-ujail"}) | {PKG + "-only"}
            and sha(temp / ENTRY) == sha(native)
            and not any(sha(p) == STOCK for p in temp.rglob("*") if not p.is_symlink()
                        and p.is_file() and p.stat().st_size == (root / ENTRY).stat().st_size),
            "control still contains C or unexpected inventory")
    only = out / "only-guest" / ENTRY
    require((temp / ENTRY).stat().st_mode & 0o7777 == 0o755, "native-only entry mode")
    only.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(temp / ENTRY, only)
    snapshot("native_only", temp)
    transact(apk, root, "add", fallback)
    require(packages(root) == expected | {PKG} and sha(root / COPY) == sha(root / ENTRY) == STOCK
            and sha(root / NATIVE) == sha(native), "installation not inert")
    for path in (NATIVE, SELECT, COPY, ENTRY):
        installed = root / path
        require(not installed.is_symlink() and installed.stat().st_mode & 0o7777 == 0o755, path)
        if path != ENTRY:
            target = out / "guest" / path
            target.parent.mkdir(exist_ok=True, parents=True)
            shutil.copy2(installed, target)
    # The unmodified selector is executed by BusyBox PID 1's test child in
    # the networkless guest. Model precisely its independent 0755 copy here.
    snapshot("installed_inert", root)
    shutil.copyfile(root / NATIVE, root / ENTRY)
    snapshot("native_fallback", root)
    shutil.copyfile(root / COPY, root / ENTRY)
    transact(apk, root, "del", PKG)
    require(packages(root) == expected and sha(root / ENTRY) == STOCK and
            not any((root / p).exists() for p in (NATIVE, COPY, SELECT)), "rollback failed")
    for tree in (root, temp):
        require(all(sha(tree / k) == v for k, v in initial.items()), "unrelated executable changed")
    for variant in ["opt-s", "opt-z", "procd", "shared"]:
        binary = builds / variant
        if binary.is_file():
            report(variant, binary)
    # Code-layout controls only: same metadata, neither a boot profile nor a
    # native-only package claim. Do not select by argv[0] inside real PID 1.
    if all((builds / key).exists() for key in ["procd", "shared"]):
        shutil.copyfile(builds / "procd", temp / "sbin/procd")
        snapshot("control_separate", temp)
        shutil.copyfile(builds / "shared", temp / "sbin/procd")
        (temp / ENTRY).unlink()
        (temp / ENTRY).hardlink_to(temp / "sbin/procd")
        snapshot("control_shared", temp)
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for key in ("host", "image", "builds", "out", "work"):
        p.add_argument("--" + key, type=Path, required=True)
    a = p.parse_args()
    # Host APK requires a disk-backed tmpdir for the private root.
    with tempfile.TemporaryDirectory(dir=a.work, prefix="ujail-pack-") as directory:
        data = compare(a.host.resolve(), a.image.resolve(), a.builds.resolve(),
                       a.out.resolve(), Path(directory).resolve())
        print(json.dumps(data, sort_keys=True, indent=2))
