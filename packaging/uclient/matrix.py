#!/usr/bin/env python3
"""Compare matched roots. No chroot, firmware operation, or global changes."""

import argparse
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess as sp
import tempfile

from package import (
    ALT,
    ARCH,
    BACKUP,
    C_VERSION,
    HTTP_VERSION,
    LINK,
    NAME,
    PRIVATE,
    SDK_APK,
    SELECTOR,
    SERVER,
    STOCK_SHA,
    TARGET,
    build,
    offline,
    require,
    sha,
)
from check import ROOT_SHA, SDK_MK, packages, squash
from consumer import verify


def transact(apk, root, action, arg):
    opts = ["--arch", ARCH, "--sync=no", "--no-logfile", "--no-scripts", "--allow-untrusted"]
    if action == "add":
        opts += ["--usermode", "--initdb"]
    offline(apk, root, *opts, action, arg)


def selector(root, work, qemu=None):
    # Relocate five absolute paths in disposable copies. On the guest
    # route we additionally confine PATH to wrappers for public applets.
    script = (root / SELECTOR).read_text()
    for key in ["target", "stock", "native", "wget_link", "alternatives"]:
        seam = f"\n{key}=/"
        require(script.count(seam) == 1, f"selector path seam {key}")
        script = script.replace(seam, f"\n{key}={shlex.quote(str(root))}/")

    runner = ["/bin/sh"]
    if qemu:
        # Without binfmt, each external applet needs an architecture shim.
        # Its fixed exec is the only host code; both the actual shell and
        # all named utilities come from this same public BusyBox.
        box = root / "bin/busybox"
        shim = work / "applets"
        shim.mkdir()
        for app in "mkdir rm rmdir cat readlink sha256sum ln cp chmod mv".split():
            path = next(p for p in (root / "bin" / app, root / "usr/bin" / app) if p.is_symlink())
            require(path.resolve() == box.resolve(), f"unexpected applet: {app}")
            file = shim / app
            cmd = shlex.join([str(qemu), "-L", str(root), str(box), app])
            file.write_text("#!/bin/sh\nexec " + cmd + ' "$@"\n')
            file.chmod(0o700)
        path = "\nPATH=/bin:/usr/bin:/sbin:/usr/sbin\n"
        require(script.count(path) == 1, "unexpected selector PATH")
        script = script.replace(path, "\nPATH=" + shlex.quote(str(shim)) + "\n")
        runner = [qemu, "-L", root, box, "ash"]

    def run(choice, reject=None, copy_only=False):
        trial = ("ln() { return 1; }\n" if copy_only else "") + script
        result = sp.run(
            [*runner, "-c", trial, "selector", choice],
            cwd=work,
            env={"LC_ALL": "C"},
            capture_output=True,
            timeout=25,
        )
        expected = (0, b"") if not reject else (1, reject.encode() + b"\n")
        require(
            (result.returncode, result.stderr) == expected, (choice, expected, result.stderr[:150])
        )
        require(not (root / (TARGET + ".owrt-select")).exists(), "stale selection lock")

    return run


def synthetic_provider(host, root, elf, work):
    """Test package replacement on a disposable root, not a release recipe.

    Give the command its own inode, identical shared-suite bytes for SquashFS
    deduplication, and actual new package ownership metadata. No hard link
    across package owners. Never exported from this temporary directory.
    """
    folder = work / "provider"
    target = folder / TARGET
    target.parent.mkdir(parents=True)
    shutil.copy(elf, target)
    for name in [ALT, "lib/apk/packages/uclient-fetch.list"]:
        (folder / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(root / name, folder / name)
    apk = host / "bin/apk"
    version = C_VERSION.rsplit("-", 1)[0] + "-r2"
    output = work / ("uclient-fetch-" + version + ".apk")
    info = {
        "name": "uclient-fetch",
        "version": version,
        "arch": ARCH,
        "description": "Disposable native-only ownership experiment",
        "license": "ISC AND (MIT OR Apache-2.0)",
        "provides": "uclient-fetch-any wget-any",
        "provider-priority": "100",
        "depends": f"ca-bundle uhttpd={HTTP_VERSION}",
    }
    for path in [folder, *folder.rglob("*")]:
        os.utime(path, (1797192260, 1797192260))
    sp.run(
        [
            host / "bin/fakeroot",
            "--",
            apk,
            "mkpkg",
            "--files",
            folder,
            "--output",
            output,
            *[s for k, v in info.items() for s in ["--info", f"{k}:{v}"]],
        ],
        env=dict(os.environ, STAGING_DIR_HOST=str(host), SOURCE_DATE_EPOCH="1797192260"),
        check=True,
    )
    transact(apk, root, "add", output)
    require(
        sha(root / TARGET) == sha(elf) and not (root / TARGET).samefile(root / SERVER),
        "replacement provider did not own its inode",
    )
    provider = (
        (root / "lib/apk/db/installed")
        .read_text()
        .split("\nP:uclient-fetch\n", 1)[1]
        .split("\n\n", 1)[0]
    )
    require(
        "V:" + version + "\n" in provider
        and "libuclient" not in provider
        and "wget-any" in provider,
        "provider still depends on libuclient or lost wget-any",
    )
    require(os.readlink(root / LINK) == "/" + TARGET, "replacement lost wget alternative")
    require(
        not any(
            sha(p) == STOCK_SHA
            for p in root.rglob("*")
            if not p.is_symlink() and p.is_file() and p.stat().st_size == 20524
        ),
        "stock command survived in native-only fixture",
    )
    return output.stat().st_size


def matrix(host, image, base, separate, shared, qemu, work):
    apk = host / "bin/apk"
    require(
        sha(host / "bin/.apk.bin") == SDK_APK and sha(host / "bin/.mksquashfs4.bin") == SDK_MK,
        "wrong SDK tools",
    )
    require(sha(image) == ROOT_SHA, "wrong root: require v0.4.1 release SquashFS")
    mk = host / "bin/mksquashfs4"
    source = work / "reference"
    sp.check_output(
        [
            host / "bin/unsquashfs4",
            "-strict-errors",
            "-processors",
            "1",
            "-d",
            source,
            "-excludes",
            image,
            "dev/console",
        ]
    )
    for item in [TARGET, ALT, SERVER, SELECTOR, PRIVATE, BACKUP, "sbin/sysupgrade", "usr/bin/owut"]:
        p = source / item
        require(not p.is_symlink() and p.resolve().is_relative_to(source), item)
    old = packages(source)
    stock = source / TARGET
    require(len(old) == 165 and NAME not in old and sha(stock) == STOCK_SHA, "unexpected release")
    preserved = {
        path: sha(source / path)
        for path in [
            "sbin/sysupgrade",
            "usr/bin/owut",
            "usr/bin/apk",
            "usr/lib/libuclient.so",
            "usr/lib/ucode/uclient.so",
            ALT,
            "etc/ssl/certs/ca-certificates.crt",
        ]
    }
    require(os.access(base, os.X_OK) and sha(base) != sha(shared), "bad baseline HTTP executable")
    sizes = {}
    repeat = ["baseline", "shared_fallback", "shared_experimental_provider", "separate_fallback"]
    packages_built = {}

    def record(label, root):
        for path, digest in preserved.items():
            require(sha(root / path) == digest, f"unrelated file changed: {path}")
        require(os.readlink(root / LINK) == "/" + TARGET, "wget alternative drift")
        # A hash and length are enough for the comparison. Free the
        # measured file before constructing the next candidate.
        with tempfile.TemporaryDirectory(dir=work) as tmp:
            sizes[label] = squash(mk, root, Path(tmp) / (label + ".sq"))

        if label in repeat:
            with tempfile.TemporaryDirectory(dir=work) as tmp:
                duplicate = squash(mk, root, Path(tmp) / (label + ".sq"))
            require(duplicate == sizes[label], f"non-deterministic repack: {label}")

    record("public_repack", source)
    shutil.copy(base, source / SERVER)
    record("baseline", source)
    control = work / "no-network"
    control.write_text("#!/bin/sh\nwget || :\nexit 0\n")
    control.chmod(0o700)
    for action in ["add", "del"]:
        try:
            transact(control, source, action, "fixture")
        except ValueError as e:
            require(str(e) == "apk attempted a repository download", "wrong offline rejection")
        else:
            raise AssertionError("missed masked downloader invocation")

    for layout, elf in [("shared", shared), ("separate", separate)]:
        use_suite = layout == "shared"
        stage = work / layout
        stage.mkdir()
        root = stage / "root"
        shutil.copytree(source, root, symlinks=True)
        pkg = build(host, root, elf, stage, qemu, use_suite)
        dump = sp.check_output([apk, "adbdump", pkg], text=True)
        require(
            f"  name: {NAME}\n" in dump
            and f"  arch: {ARCH}\n" in dump
            and f"    - uclient-fetch={C_VERSION}" in dump
            and f"    - libuclient20201210={C_VERSION}" in dump
            and (f"    - uhttpd={HTTP_VERSION}" in dump) == use_suite,
            "bad pins",
        )
        packages_built[layout] = dict(bytes=pkg.stat().st_size, sha256=sha(pkg))
        if use_suite:
            verify(host, root, qemu, stage, pkg)  # real control before add
        transact(apk, root, "add", pkg)
        target, backup, server = root / TARGET, root / BACKUP, root / SERVER
        native = server if use_suite else root / PRIVATE
        require(
            packages(root) == old | {NAME}
            and sha(target) == sha(backup) == STOCK_SHA
            and not backup.samefile(target),
            "installation not inert or recovery copy aliased",
        )
        sp.run(
            [qemu, "-L", root, root / "bin/busybox", "ash", "-n", root / SELECTOR],
            env={"LC_ALL": "C"},
            check=True,
            capture_output=True,
            timeout=5,
        )
        choose = selector(root, stage)
        if use_suite:
            choose("native", "Not the matching executable")
            require(sha(target) == STOCK_SHA, "wrong server activated")
            shutil.copy(shared, server)
        record(layout + "_installed_off", root)
        mode = native.stat().st_mode & 0o777
        native.chmod(mode & ~0o111)
        choose("native", "Not the matching executable")
        native.chmod(mode)
        link = root / LINK
        link.unlink()
        choose("native", "Unexpected wget alternative")
        link.symlink_to("/" + TARGET)
        backup.write_bytes(b"bad recovery")
        choose("native", "Invalid recovery copy")
        require(sha(target) == STOCK_SHA, "activation after failed preflight")
        shutil.copyfile(stock, backup)
        choose("native")
        choose("native")
        require(
            sha(target) == sha(elf) and target.samefile(native), "not the selected, pinned inode"
        )
        verify(host, root, qemu, stage, pkg)
        record(layout + "_fallback", root)
        if use_suite:
            # A package's atomic server revert must not change the wget inode.
            shutil.copy(base, stage / "new")
            (stage / "new").replace(server)
            require(
                os.access(server, os.X_OK)
                and sha(server) == sha(base)
                and not target.samefile(server)
                and sha(target) == sha(elf),
                "unexpected reversion",
            )
        choose("stock")
        choose("stock")
        require(
            not target.samefile(backup) and sha(target) == STOCK_SHA, "restore was not independent"
        )
        if use_suite:
            shutil.copy(shared, server)
        guest_choose = selector(root, stage, qemu)
        guest_choose("native")
        require(sha(target) == sha(elf) and target.samefile(native), "guest selection drift")
        guest_choose("stock")
        require(sha(target) == STOCK_SHA and not target.samefile(backup), "guest restore drift")
        choose("native", copy_only=True)
        require(not target.samefile(native) and sha(target) == sha(elf), "copy selection")
        choose("stock")
        target.write_bytes(b"unknown")
        choose("native", "Unknown uclient-fetch; refusing to overwrite")
        require(target.read_bytes() == b"unknown", "unknown command overwritten")
        shutil.copyfile(stock, target)
        if use_suite:
            shutil.copy(base, server)
        verify(host, root, qemu, stage, pkg)
        transact(apk, root, "del", NAME)
        require(
            packages(root) == old
            and not any((root / p).exists() for p in [BACKUP, PRIVATE, SELECTOR])
            and sha(target) == STOCK_SHA,
            "rollback drift",
        )
        # A matched command-only comparison holds the release package
        # metadata fixed. Do not claim removal from this byte substitution.
        if use_suite:
            shutil.copy(shared, server)
        shutil.copy(elf, target)
        require(sha(target) == sha(elf), "wrong experimental command")
        record(layout + "_no_recovery_files", root)
        if use_suite:
            # Actual package-level replacement, in a fresh tree. Preserve
            # libuclient and the ucode module, not an imaginary DSO saving.
            experiment = stage / "provider-root"
            shutil.copytree(source, experiment, symlinks=True)
            shutil.copy(shared, experiment / SERVER)
            packages_built["experimental_provider_bytes"] = synthetic_provider(
                host, experiment, shared, stage
            )
            require(packages(experiment) == old, "provider changed unrelated packages")
            verify(host, experiment, qemu, stage, pkg)
            record("shared_experimental_provider", experiment)
    return dict(
        root_sha256=ROOT_SHA,
        sdk_apk=SDK_APK,
        sdk_mksquashfs=SDK_MK,
        elf={
            name: dict(bytes=exe.stat().st_size, sha256=sha(exe))
            for name, exe in [
                ("server", base),
                ("command", separate),
                ("suite", shared),
                ("stock", stock),
            ]
        },
        squashfs=sizes,
        repeated_identical=repeat,
        selectors=["host sh", "guest BusyBox ash and packaged applets (QEMU PATH adapters)"],
        artifacts=packages_built,
        consumers="6 roots x HTTP/HTTPS: signed apk index query, missing-key rejection, retrieval argv + unmodified owut HTTP functions in ucode",
        recovery="Both layouts: reject wrong modes/links/backup/unknown; idempotent native/stock; "
        "hardlink and copy; server rename; offline SDK add/del and masked-wget controls",
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    keys = ["host", "image", "base", "separate", "shared", "qemu"]
    for key in keys:
        p.add_argument("--" + key, type=Path, required=True)
    a = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="uclient-pack-") as directory:
        print(
            json.dumps(matrix(*(getattr(a, k).resolve() for k in keys), Path(directory)), indent=2)
        )
