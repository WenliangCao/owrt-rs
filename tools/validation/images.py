"""Assemble three isolated offline root filesystems. No package hooks run."""
import hashlib
import json
import lzma
import os
from pathlib import Path
import shlex
import shutil
import stat
import struct
import subprocess as sp
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "packaging/validation"))
from apk_profile import (BACKUP, BASE, CLI, CONTROL, DSO, EPOCH, META, SELECTOR, SPLIT_VERSION,
                         STOCK_VERSION, UCI, VERSIONS, build, closure, digest, record, require)


def scripts(root):
    with tarfile.open(root / "lib/apk/db/scripts.tar.gz") as archive:
        return {member.name.split(".")[-1]: archive.extractfile(member).read()
                for member in archive if member.name.startswith("ubox-")}


def inventory(root):
    """Check all regular files, modes and link targets outside the change list."""
    result = {}
    for p in root.rglob("*"):
        mode = p.lstat().st_mode
        if stat.S_ISLNK(mode):
            contents = os.readlink(p)
        elif stat.S_ISREG(mode):
            contents = digest(p)
        else:
            contents = None
        result[p.relative_to(root)] = mode, contents
    return result


def reference(published):
    record(published, "ubox")
    before = inventory(published)
    digest_all = hashlib.sha256()
    for path, (mode, content) in sorted(before.items()):
        digest_all.update(f"{path}\0{mode:o}\0{content or ''}\0".encode())
    require(digest_all.hexdigest() == "62e05454dcd857f59dbeccb9362f3589a3a88921b40800741aa73b362658d7ee",
            "expected the unmodified published root (including permissions and symlinks)")
    return before


# Only for our fresh, throwaway DB and local, unsigned test packages.
ADD = ("--usermode", "--initdb", "--allow-untrusted", "--no-scripts", "--no-logfile", "--sync=no", "add")


def guarded_apk(host, root, *args):
    """The pinned SDK fetches via wget; a failed fetch need not fail apk."""
    with tempfile.TemporaryDirectory(prefix="apk-path-", dir=root.parent) as tmp:
        path = Path(tmp)
        # Only the SDK launcher needs bash and dirname. No real downloader.
        for tool in ("bash", "dirname"):
            (path / tool).symlink_to(shutil.which(tool))
        attempts = path / "attempts"
        wget = path / "wget"
        wget.write_text(f'#!/bin/sh\necho x >> {shlex.quote(str(attempts))}\nexit 4\n')
        wget.chmod(0o700)
        proc = sp.run([host / "bin/apk", "--root", root, "--arch", "aarch64_cortex-a53",
                       "--no-network", "--no-cache", *args], text=True, stdout=sp.PIPE,
                      env={"PATH": str(path), "LC_ALL": "C", "SOURCE_DATE_EPOCH": str(EPOCH)})
        if attempts.exists():
            raise ValueError(f"apk attempted {len(attempts.read_bytes().splitlines())} download(s), "
                             f"exit status {proc.returncode}")
        proc.check_returncode()
        return proc.stdout


def install(host, published, root, archives, mode, before):
    # Use a non-tmpfs scratch parent so apk accepts local offline packages.
    sp.run(["cp", "-a", published, root], check=True)

    def local_apk(*args):
        return guarded_apk(host, root, "--repositories-file", "/dev/null", *args)

    print(local_apk(*ADD, *archives), end="")
    result = inventory(root)
    allowed = {
        Path("etc/apk/world"), Path("lib/apk/db/installed"), Path("lib/apk/db/scripts.tar.gz"),
        Path("lib/apk/packages/owrt-control-plane.list"), UCI, META / "release.json", META / "rust.sha256",
    }
    if mode != "baseline":
        allowed.add(CLI)
    if mode == "fallback":
        allowed.update((BACKUP, SELECTOR))
    if mode == "native-only":
        allowed.update((DSO, Path("lib/apk/packages/ubox.list")))
    changed = {p for p in before.keys() | result.keys() if before.get(p) != result.get(p)}
    require(changed <= allowed, f"unrelated paths changed: {sorted(changed - allowed)}")
    require(scripts(root) == scripts(published), "ubox lifecycle drift")
    require((root / "lib/apk/db/installed").read_text().count("\nP:") == 165, "package count")
    for p, owner in [(CLI, "ubox" if mode == "baseline" else CONTROL),
                     (UCI, CONTROL), ("sbin/kmodloader", "ubox")]:
        info = local_apk("info", "--who-owns", "/" + str(p))
        version = VERSIONS[mode] if owner == CONTROL else (
            SPLIT_VERSION if mode == "native-only" else STOCK_VERSION)
        require(f"owned by {owner}-{version}" in info, f"wrong owner: {info}")
    require((root / DSO).is_file() == (mode != "native-only"), "unexpected DSO state")
    require((root / BACKUP).is_file() == (mode == "fallback"), "unexpected fallback state")
    require((root / UCI).samefile(root / CLI) == (mode != "baseline"), "hardlink lost")
    for manifest in ("rust.sha256", "stock.sha256"):
        for row in (root / META / manifest).read_text().splitlines():
            expected, path = row.split()
            require(digest(root / path.lstrip("/")) == expected, f"manifest drift: {path}")
    if mode == "native-only":
        require(not any("libvalidate" in str(path) for path in result), "stale provider")
        require("libvalidate.so" not in (root / "lib/apk/db/installed").read_text(), "stale metadata")
    return len(changed)


def squash(root, stage, mode, *, separate_owners=False):
    output = stage / f"{mode}.sq"
    mk = Path(os.environ.get("MKSQUASHFS", "mksquashfs"))
    un = mk.with_name("unsquashfs")
    env = dict(os.environ)
    env.pop("SOURCE_DATE_EPOCH", None)
    if "SQFSLIB" in env:
        env["LD_LIBRARY_PATH"] = env["SQFSLIB"]
    sp.run([mk, root, output, "-noappend", "-no-xattrs", "-all-root", "-comp", "xz",
            "-b", "256k", "-processors", "2", "-all-time", str(EPOCH), "-mkfs-time", str(EPOCH)],
           check=True, stdout=sp.DEVNULL, env=env)
    with output.open("rb") as f:
        sb = f.read(48)
    require(sb[:4] == b"hsqs", "wrong squashfs")
    size, = struct.unpack_from("<Q", sb, 40)
    # Check decompression, links and contents; the root handed to apk
    # isn't itself evidence about what the compression step retained.
    extracted = stage / f"{mode}-unpacked"
    sp.run([un, "-d", extracted, "-processors", "2", "-no-progress", output, "sbin/uci",
            "sbin/validate_data", "sbin/kmodloader", "lib", "usr/libexec/owrt-stock/sbin",
            *(["sbin", "etc/modules.conf", "usr/sbin"] if separate_owners else [])],
           stdout=sp.DEVNULL, check=True, env=env)
    for name in (UCI, CLI, DSO, BACKUP, "sbin/kmodloader"):
        expected = root / name
        actual = extracted / name
        require(actual.exists() == expected.exists(), f"bad presence: {name}")
        if expected.is_file():
            require(digest(actual) == digest(expected), f"bad decompression: {name}")
    require((extracted / UCI).samefile(extracted / CLI) == (mode != "baseline" and not separate_owners),
            "archive links")
    return {"used": size, "padded": output.stat().st_size, "sha256": digest(output)}


def sample(qemu, root, binary):
    result = sp.run([qemu, "-L", root, binary, "and(integer,range(1,9))", "7"],
                    check=True, capture_output=True, timeout=15)
    require(not result.stdout and result.stderr == b"and(integer,range(1,9)) - 7 = true\n",
            "wrong validation entry")


def recovery(root, qemu, *, cli=CLI, backup=BACKUP, selector=SELECTOR, provider=DSO, verify=sample):
    """Exercise the actual selector in release BusyBox ash and a host shell."""
    native, live, stock = root / UCI, root / cli, root / backup
    baseline, candidate = digest(stock), digest(native)
    release_script = (root / selector).read_text()
    for key, path in (("live", cli), ("native", UCI), ("stock", backup), ("lib", "lib")):
        old = f"{key}=/{path}\n"
        require(release_script.count(old) == 1, "selector path drift")
        release_script = release_script.replace(old, key + "=" + shlex.quote(str(root / path)) + "\n")
    busybox = root / "bin/busybox"
    prefix = []
    for applet in ("mktemp", "sha256sum", "cp", "ln", "rm", "rmdir", "mv", "readlink"):
        target = next(p for p in (root / "bin" / applet, root / "usr/bin" / applet) if p.is_symlink())
        require(target.resolve(strict=True) == busybox, "unknown applet")
        cmd = shlex.join(map(str, [qemu, "-L", root, busybox, applet]))
        prefix.append(f'{applet}() {{ {cmd} "$@"; }}\n')
    require((root / "bin/sync").resolve(strict=True) == busybox, "missing sync applet")
    for shell, wrappers in [(["/bin/sh"], ""), ([qemu, "-L", root, busybox, "ash"], "".join(prefix))]:
        # No host-wide sync from an offline fixture. Durability on overlay
        # storage is a device gate, not a result of these process tests.
        wrappers += "sync() { :; }\n"

        def select(mode, success=True, fault=""):
            proc = sp.run([*shell, "-s", mode], input=(wrappers + fault + release_script).encode(),
                          timeout=60, capture_output=True)
            require((proc.returncode == 0) == success, f"selector: {mode} {proc.returncode} {proc.stderr}")
            require(not list(live.parent.glob(cli.name + ".??????")), "staging data left behind")

        initial = live.stat().st_ino
        select("invalid", False)
        select("native")
        require(live.stat().st_ino == initial, "repeated activation rewrote a file")
        for applet in ("cp", "sync", "mv"):
            select("stock", False, applet + "() { return 7; }\n")
            require(live.stat().st_ino == initial and digest(live) == candidate, "torn update")
        for path in (stock, root / provider):
            data = path.read_bytes()
            path.write_bytes(b"wrong")
            select("stock", False)
            require(digest(live) == candidate, "selected bad fallback")
            path.write_bytes(data)
        select("stock")
        require(not live.samefile(stock) and digest(live) == baseline and digest(native) == candidate,
                "coupled stock restoration")
        verify(qemu, root, live)
        current = live.stat().st_ino
        select("stock")
        require(current == live.stat().st_ino, "unnecessary stock rewrite")
        live.unlink()
        live.symlink_to(stock)
        select("native", False)
        require(live.is_symlink(), "replaced symlink")
        live.unlink()
        shutil.copy2(stock, live)
        select("native", fault="ln() { return 1; }\n")
        require(not live.samefile(native) and digest(live) == candidate, "copy fallback failed")
        select("stock")
        select("native")
        require(live.samefile(native), "normal activation did not reuse native ELF")
        verify(qemu, root, live)
    # Model generic recovery's last rename. A symlink here would now
    # accidentally execute the C UCI program for a validation request.
    replacement = native.with_name("uci-replacement")
    shutil.copy2(root / "usr/libexec/owrt-stock/sbin/uci", replacement)
    replacement.replace(native)
    verify(qemu, root, live)
    select("stock")
    select("native", False)
    verify(qemu, root, live)
    print("verified independent restore, idempotence, link/copy failures, provider drift and stock re-entry")


def development_package(work, published, qemu):
    """The layered development package must never activate validation."""
    for setting, elf in (("n", "stock/base-uci"), ("y", "native/arm/validate_data")):
        scratch = work / f"private-{setting}"
        scratch.mkdir()
        for filename in ("rules.mk", "package.mk"):
            (scratch / filename).touch()
        sp.run(["make", "-s", "-f", ROOT / "tools/validation/package.mk", "probe",
                f"SCRATCH={scratch}", f"INPUT={work / elf}", f"CONFIG_OWRT_UCI_VALIDATION={setting}"],
               cwd=ROOT / "packaging/openwrt/owrt-uci", check=True)
        require(("--features validation" in (scratch / "compile.txt").read_text()) == (setting == "y"),
                "wrong feature selection")
        require(next((scratch / "build").glob("*/uci/src/validate/mod.rs")).is_file(), "missing source")
        root = scratch / "out"
        private = root / "usr/libexec/owrt-uci/validate_data"
        require(not (root / CLI).exists() and private.exists() == (setting == "y"), "unexpected applet")
        if setting == "y":
            require(private.samefile(root / "usr/sbin/uci-rs"), "duplicated private applet")
            sample(qemu, published, private)


def images(work, published, host, qemu, before):
    development_package(work, published, qemu)
    print("literal DSO inventory:", closure(published))
    results = {}
    for mode in VERSIONS:
        binary = work / ("stock/base-uci" if mode == "baseline" else "native/arm/validate_data")
        output = work / f"apk-{mode}"
        archives = build(published, host, binary, output, mode, EPOCH)
        with tempfile.TemporaryDirectory(prefix="validation-apk-", dir=ROOT.parent) as tmp:
            root = Path(tmp) / "root"
            changed = install(host, published, root, archives, mode, before)
            sample(qemu, root, root / CLI)
            size = squash(root, work, mode)
            results[mode] = {"files_changed": changed, "elf": binary.stat().st_size,
                             "elf_xz6": len(lzma.compress(binary.read_bytes(), preset=6)),
                             "elf_sha256": digest(binary), "rootfs": size,
                             "apks": {p.name: p.stat().st_size for p in archives}}
            print(mode, json.dumps(results[mode], sort_keys=True), flush=True)
            if mode == "fallback":
                recovery(root, qemu)
    standalone = work / "native/arm/standalone"
    sample(qemu, published, standalone)
    results["standalone_applet_only"] = {
        "elf": standalone.stat().st_size, "elf_sha256": digest(standalone),
        "elf_xz6": len(lzma.compress(standalone.read_bytes(), preset=6))}
    return results
