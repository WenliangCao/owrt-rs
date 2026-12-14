"""Offline-only, transactional profile builds on a pinned disposable AX3000T root."""
from contextlib import nullcontext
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
REPO = HERE.parents[1]
# Use the existing offline downloader tripwire and exact release comparator.
sys.path.insert(0, str(HERE.parent / "cgi-io"))
CGI = runpy.run_path(str(HERE.parent / "cgi-io/check.py"))
sys.path.pop(0)
offline, require, sha = (CGI[key] for key in ("offline", "require", "sha"))
TOOLS = {".apk.bin": CGI["SDK_APK"], ".mksquashfs4.bin": CGI["SDK_MK"],
         ".unsquashfs4.bin": "8fe5be65cb1b994ac4d837e063e6f59204110aa89380dcf728d7bdd5bdf74ec0"}
ENTRIES = {
    "sbin/urngd": "57c339bc50f29367e697ed70aa5da0441f3991bbcde0eb08905bee4e5ac2315e",
    "usr/bin/getrandom": "023699e2c46606b7ee66a29e7da70bd5d4a8ead9b5d1e641481ee923352f6cb0",
    "sbin/urandom_seed": "91c097d29c20a828c8481eb4d300477fea9da345b485f716de519019a5236550",
    "lib/preinit/81_urandom_seed": "b399c9ba540286ead6024cf6223d37212efe0a6979f157737279f8be58278132",
}
INIT = {"etc/init.d/urngd": "acf65a0a31973b594dd4b717a10e0ea06e220af71ec3250f14468919dc6792e3",
        "etc/init.d/urandom_seed": "9954389574f10d45d2f8f8d4f736cce55eae506c6ef2803c249bd864b734af05"}
VERSION = {"urngd": "2025.10.03~f17e33d9-r1", "urandom-seed": "3", "getrandom": "2025.10.30~6f78fa49-r1"}
BASE = Path("usr/libexec/owrt-entropy")
SELECT = Path("usr/sbin/owrt-select-entropy")
NATIVE = BASE / "native"
ELF = NATIVE / "entropy-rs"
HOOK = "81_urandom_seed"
PUBLIC_HOOK = Path("lib/preinit") / HOOK
S00 = "etc/rc.d/S00urngd"
S99 = "etc/rc.d/S99urandom_seed"
CORE = "owrt-entropy-core"
sys.path.insert(0, str(HERE.parent / "validation"))
sys.path.insert(0, str(REPO / "tools/validation"))
import apk_profile as profile
import images


def verify(root):
    for name, digest in {**ENTRIES, **INIT}.items():
        file = root / name
        require(not file.is_symlink() and file.resolve().is_relative_to(root) and
                stat.S_ISREG(file.stat().st_mode) and sha(file) == digest, f"unexpected {name}")
    require(not (root / BASE).exists() and not (root / BASE).is_symlink(), "already staged")
    for path in [S00, S99]:
        require((root / path).is_symlink() and os.readlink(root / path) ==
                "../init.d/" + Path(path).name[3:], "unexpected init link")


def stock(host, image, dest):
    for name, digest in TOOLS.items():
        require(sha(host / "bin" / name) == digest, f"wrong SDK host binary: {name}")
    require(sha(image) == CGI["ROOT_SHA"], "expected v0.4.1 release root")
    sp.check_output([host / "bin/unsquashfs4", "-strict-errors", "-processors", "1",
                     "-d", dest, "-excludes", image, "dev/console"])
    verify(dest)


def selector(native, root):
    def check(file, digest):
        mode = "-rw-r--r--" if file.name in (HOOK, "libubox.so.20260213", "libgcc_s.so.1") else "-rwxr-xr-x"
        return f"check /{file} {digest} {mode}"
    common = [check(BASE / "stock" / Path(k).name, v) for k, v in ENTRIES.items()]
    common.extend(check(Path(k), v) for k, v in INIT.items())
    common.append(check(PUBLIC_HOOK, sha(HERE / "dispatch.in")))
    common.extend(f"link /{path} {destination(path, True)}" for path in ENTRIES
                  if Path(path) != PUBLIC_HOOK)
    common.extend(f"link /{path} ../init.d/{Path(path).name[3:]}" for path in (S00, S99))
    for file in ("lib/libc.so", "lib/libubox.so.20260213", "lib/libgcc_s.so.1",
                 "bin/busybox", "sbin/uci"):
        common.append(check(Path(file), sha(root / file)))
    common.append("link /lib/ld-musl-aarch64.so.1 libc.so")
    active = [check(ELF, sha(native)), check(NATIVE / HOOK, sha(HERE / HOOK))]
    active.extend(f"link /{NATIVE}/{app} entropy-rs"
                  for app in ("load-urandom-seed", "getrandom", "urngd", "urandom_seed"))
    return (HERE / "select.in").read_text().replace("@CHECK_BOTH@", "\n".join(common)).replace(
        "@CHECK_NATIVE@", "\n".join("    " + item for item in active))


def destination(path, fallback):
    return os.path.relpath(BASE / ("current" if fallback else "native") / Path(path).name,
                           Path(path).parent)


def inventory(apk, root):
    info = offline(apk, root, "query", "--installed", "--fields", "name,version,depends",
                   "--format", "json", "*")
    info = {entry["name"]: entry for entry in json.loads(info)}
    for p, version in VERSION.items():
        require(info[p]["version"] == version, f"unexpected {p} version")
    reverse = {}
    for dep in [*VERSION, "libc", "libubox20260213", "libgcc1", "busybox"]:
        reverse[dep] = sorted(d for d, meta in info.items() if any(
            re.split("[~=<>]", key)[0] == dep for key in meta.get("depends", [])))
    require(all(set(reverse[name]) <= VERSION.keys() for name in VERSION), "new external package consumer")
    needed, mentions, rng_symbols = {}, {}, {}
    for path in sorted(root.rglob("*")):
        if path.is_symlink() or not path.is_file():
            continue
        name = str(path.relative_to(root))
        data = path.read_bytes()
        if data.startswith(b"\x7fELF"):
            dynamic = sp.check_output(["readelf", "-d", path], text=True, stderr=sp.DEVNULL)
            needed[name] = sorted(re.findall(r"\(NEEDED\).*?\[(.*?)\]", dynamic))
        tokens = [s for s in ("urngd", "getrandom", "urandom_seed", "urandom.seed") if s.encode() in data]
        if tokens:
            mentions[name] = tokens
            # The shipped binaries lack ELF section tables. --dyn-syms alone
            # silently misses their imports. Use the actual dynamic segment.
            if name in needed and "getrandom" in tokens:
                symbols = sp.check_output(["readelf", "-W", "-sD", path], text=True)
                rng_symbols[name] = {
                    "absolute_cli_path": b"/usr/bin/getrandom" in data,
                    "import": bool(re.search(r"\bUND\s+getrandom$", symbols, re.M)),
                    "definition": bool(re.search(r"\b[0-9]+\s+getrandom$", symbols, re.M))}
    require(rng_symbols["lib/libc.so"]["definition"] and rng_symbols["usr/sbin/dropbear"]["import"],
            "ELF scanner missed known stripped dynamic symbols")
    return {"package_consumers": {k: len(v) for k, v in reverse.items()},
            "getrandom_symbols": rng_symbols,
            "original": {k: info[k] for k in VERSION}, "elf_count": len(needed),
            "links": {k: needed[k] for k in ("sbin/urngd", "usr/bin/getrandom")},
            "other_needed": {lib: sum(lib in deps for p, deps in needed.items() if p not in ENTRIES)
                             for lib in needed["sbin/urngd"]}, "string_mentions": mentions}


def package_set(host, root, native, out, *, fallback):
    """Retain package owners, capabilities, init scripts and package lifecycle.
    Each application depends on a single private, same-version executable.
    This is not a feed or a supported live upgrade path.
    """
    verify(root)
    require(not native.is_symlink() and native.is_file(), "native ELF must be a regular file")
    header = sp.check_output(["readelf", "-hl", native], text=True)
    require("AArch64" in header and "INTERP" not in header, "non-static or wrong architecture")
    out.mkdir(parents=True, exist_ok=False)
    suffix = "-r947" if fallback else "-r948"
    core_version = "0.1.0" + suffix
    with tempfile.TemporaryDirectory(dir=out) as folder:
        core = Path(folder) / CORE
        (core / NATIVE).mkdir(parents=True)
        shutil.copyfile(native, core / ELF)
        (core / ELF).chmod(0o755)
        notices = REPO / "components/entropy/platform/vendor"
        license_file = core / BASE / "COPYING.jitter"
        license_file.write_text("\n".join(p.read_text(encoding="utf-8-sig").split("*/", 1)[0] + "*/"
                                         for p in sorted(notices.glob("jitter*"))))
        license_file.chmod(0o644)
        if fallback:
            (core / BASE / "current").symlink_to("stock")
            (core / SELECT).parent.mkdir(parents=True)
            (core / SELECT).write_text(selector(native, root))
            (core / SELECT).chmod(0o755)
        listing = core / f"lib/apk/packages/{CORE}.list"
        listing.parent.mkdir(parents=True)
        paths = sorted(f for f in core.rglob("*") if f.is_file() or f.is_symlink())
        listing.write_text("".join(f"/{path.relative_to(core)}\n" for path in paths))
        listing.chmod(0o644)
        meta = {"P": CORE, "A": "aarch64_cortex-a53", "o": CORE,
                "T": "OpenWrt entropy applets", "L": "(MIT OR Apache-2.0) AND BSD-3-Clause",
                "U": "https://github.com/WenliangCao/owrt-rs", "D": "busybox"}
        result = [profile.package(root, host, core, out, meta, core_version, profile.EPOCH)]
        for app, version in VERSION.items():
            files = Path(folder) / app
            info = profile.copy_payload(root, files, app)
            require(info["V"] == version, "unverified package version")
            extra = []
            for name in ENTRIES:
                file = files / name
                if not file.exists():
                    continue
                require(not file.is_symlink() and sha(file) == ENTRIES[name], "unexpected payload")
                (files / NATIVE).mkdir(parents=True, exist_ok=True)
                if fallback:
                    backup = BASE / "stock" / file.name
                    (files / backup).parent.mkdir(exist_ok=True)
                    file.rename(files / backup)
                    extra.append(backup)
                else:
                    file.unlink()
                if fallback and file.name == HOOK:
                    shutil.copyfile(HERE / "dispatch.in", file)
                    file.chmod(0o644)
                else:
                    file.symlink_to(destination(name, fallback))
                path = NATIVE / file.name
                if file.name == HOOK:
                    shutil.copyfile(HERE / HOOK, files / path)
                    (files / path).chmod(0o644)
                    (files / NATIVE / "load-urandom-seed").symlink_to("entropy-rs")
                    extra.append(NATIVE / "load-urandom-seed")
                else:
                    (files / path).symlink_to("entropy-rs")
                extra.append(path)
            require(extra, f"{app} owns no applet")
            profile.write_list(files, app, extra)
            deps = [f"{CORE}={core_version}"]
            if fallback:
                deps.extend(info["D"].split())
                if app == "urngd":
                    deps.append("libgcc1")
            info["D"] = " ".join(deps)
            result.append(profile.package(root, host, files, out, info, version.split("-r")[0] + suffix,
                                          profile.EPOCH, lifecycle=version))
    return result


def lifecycle(root):
    scripts = {}
    with tarfile.open(root / "lib/apk/db/scripts.tar.gz") as db:
        for member in db:
            for name in VERSION:
                if member.name.startswith(name + "-"):
                    action = member.name.rsplit(".", 1)[-1]
                    key = f"{name}:{action}"
                    require(key not in scripts, "duplicate lifecycle hook")
                    scripts[key] = hashlib.sha256(db.extractfile(member).read()).hexdigest()
    require(len(scripts) == 6, "missing lifecycle hooks")
    return scripts


def install(host, tree, packages, before, fallback, native):
    apk = host / "bin/apk"
    offline(apk, tree, "--arch", "aarch64_cortex-a53", *images.ADD, *packages)
    after = images.inventory(tree)
    allowed = {Path(p) for p in ENTRIES} | {
        Path("etc/apk/world"), Path("lib/apk/db/installed"), Path("lib/apk/db/scripts.tar.gz"),
        SELECT, BASE, Path("usr/libexec"),
        *(Path(f"lib/apk/packages/{name}.list") for name in [CORE, *VERSION])}
    changed = {p for p in before.keys() | after.keys() if before.get(p) != after.get(p)}
    require(all(p in allowed or BASE in p.parents for p in changed), "unrelated package mutation")
    require(len(CGI["packages"](tree)) == 166 and CORE in CGI["packages"](tree), "wrong APK set")
    for key in ENTRIES:
        path = tree / key
        if fallback and path.name == HOOK:
            require(not path.is_symlink() and sha(path) == sha(HERE / "dispatch.in"),
                    "missing late preinit selection")
            require(sha(tree / BASE / "current" / HOOK) == ENTRIES[key], "wrong recovery hook")
            continue
        require(path.is_symlink() and os.readlink(path) == destination(key, fallback)
                and path.resolve().is_relative_to(tree), "wrong public link")
        expected = ENTRIES[key] if fallback else sha(HERE / HOOK if path.name == HOOK else native)
        require(sha(path) == expected, "wrong application at entry point")
    if not fallback:
        require(not (tree / SELECT).exists() and not (tree / BASE / "stock").exists(),
                "unexpected recovery payload")
        for path, (_, digest) in after.items():
            require(digest not in ENTRIES.values(), f"legacy copy retained: {path}")
    require(sha(tree / ELF) == sha(native), "candidate changed upon installation")
    for p in INIT:
        require(sha(tree / p) == INIT[p], "procd startup changed")


def compare(host, root, builds, out, work, reserve=nullcontext):
    """root is a fresh unpack of stock() only, never a live filesystem."""
    verify(root)
    report = {"inventory": inventory(host / "bin/apk", root), "profiles": {}, "elf": {},
              "transactions": {}, "lifecycle": lifecycle(root)}
    before = images.inventory(root)
    result = report["profiles"]

    def capture(name, tree):
        path = work / (name + ".sq")
        with reserve("squash-" + name):
            result[name] = CGI["squash"](host / "bin/mksquashfs4", tree, path)
        # Four byte-identical (up to transport padding) full roots go
        # straight to the isolated UBI fixture before temporary cleanup.
        if name not in ("baseline", "installed_stock", "native_only", "control_shared"):
            path.unlink()
        print(name, result[name]["bytes"], file=sys.stderr, flush=True)

    for name in ("native", "shared", "uci"):
        file = builds / name
        report["elf"][name] = {"sha256": sha(file), "bytes": file.stat().st_size,
                               "sections": CGI["sections"](file)}
    native = builds / "native"
    capture("baseline", root)
    for mode in ("fallback", "native-only"):
        fallback = mode == "fallback"
        apks = package_set(host, root, native, out / mode, fallback=fallback)
        tree = work / mode
        shutil.copytree(root, tree, symlinks=True)
        install(host, tree, apks, before, fallback, native)
        once = images.inventory(tree)
        install(host, tree, apks, before, fallback, native)
        require(images.inventory(tree) == once, "same APK transaction is not idempotent")
        require(lifecycle(tree) == report["lifecycle"], "lifecycle drift")
        report["transactions"][mode] = {p.name: {"bytes": p.stat().st_size, "sha256": sha(p)}
                                        for p in apks}
        # Only the actually installed APK payload enters the guest. The
        # installed stock selection, real selector and rollback are tested.
        stage = out / (mode + "-guest")
        shutil.copytree(tree / BASE, stage / BASE, symlinks=True)
        for key in [*ENTRIES, *INIT, S00, S99, *([SELECT] if fallback else [])]:
            (stage / key).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(tree / key, stage / key, follow_symlinks=False)
        if fallback:
            capture("installed_stock", tree)
            current = tree / BASE / "current"
            tmp = current.with_name("next")
            tmp.symlink_to("native")
            tmp.replace(current)
            for name in ENTRIES:
                path = tree / BASE / "current" / HOOK if Path(name).name == HOOK else tree / name
                require(sha(path) == sha(HERE / HOOK if Path(name).name == HOOK else native),
                        "wrong selected applet")
            capture("native_fallback", tree)
            tmp.symlink_to("stock")
            tmp.replace(current)
            require(all(sha(tree / BASE / "current" / Path(name).name) == value
                        for name, value in ENTRIES.items()), "restore failed")
            shutil.rmtree(tree)
        else:
            capture("native_only", tree)
            # Layout controls: same package metadata, neither a supported
            # activation nor an assertion about other optional UCI features.
            shutil.copyfile(builds / "uci", tree / "sbin/uci")
            capture("control_separate", tree)
            shutil.copyfile(builds / "shared", tree / "sbin/uci")
            (tree / ELF).unlink()
            (tree / ELF).hardlink_to(tree / "sbin/uci")
            capture("control_shared", tree)
            shutil.rmtree(tree)
    return report
