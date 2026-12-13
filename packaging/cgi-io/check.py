#!/usr/bin/env python3
"""Offline package install, activation, recovery and compressed rootfs comparison.

Only a fresh copy of the public v0.4.1 release is changed. No package scripts,
chroot, service, network, guest /sbin/sysupgrade or device is used.
"""
import argparse
from collections import Counter
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess as sp
import tempfile

from build import (COPY, ENTRIES, NAME, SELECTOR, SERVER, STOCK_SHA, TARGET, build,
                   offline, require, sha, verify_elf)

ROOT_SHA = "c45689d41e3de807aeefd69b91e5b479a5f6e0938053b91901e905670d8d7ec6"
SDK_MK = "f90939cea60780c8ec188d2dac22b2b4ac2b84cee16fb120480a5d6c5f55c5c2"
SDK_APK = "333ac1a66c2d616bedbb3bdf8d1d80fdf4e19f8512e0f4241bf8e865dd710930"


def squash(tool, src, dest):
    """Match the Filogic block, XZ and no-padding options with normalized timestamps."""
    sp.check_output([tool, src, dest, "-nopad", "-noappend", "-root-owned",
                     "-comp", "xz", "-Xpreset", "9", "-Xe", "-Xlc", "0", "-Xlp", "2",
                     "-Xpb", "2", "-b", "256k", "-no-xattrs", "-processors", "1",
                     "-repro-time", "0", "-quiet", "-no-progress"],
                    env={k: v for k, v in os.environ.items() if k != "SOURCE_DATE_EPOCH"})
    return {"bytes": dest.stat().st_size, "sha256": sha(dest)}


def sections(elf):
    """Explain the marginal ELF size. NOBITS is memory, not file data."""
    rows = sp.check_output(["readelf", "-W", "-S", elf], text=True)
    fields = re.findall(r"^\s*\[\s*\d+\] (\.\S+)\s+\S+\s+\S+\s+\S+\s+([0-9a-fA-F]+)\s",
                        rows, re.MULTILINE)
    sizes = {k: int(v, 16) for k, v in fields
             if k in (".text", ".rodata", ".data.rel.ro", ".data", ".bss")}
    require(".text" in sizes and ".bss" in sizes, "unexpected ELF section table")
    return sizes


def applets(root, qemu):
    answers = {}
    for entry in ENTRIES:
        name = "cgi-" + entry
        link = root / "www/cgi-bin" / name
        require(os.readlink(link) == "../../usr/libexec/cgi-io"
                and link.resolve() == root / TARGET, "unexpected CGI link")
        # No session or valid path. Compare the actual C and Rust release
        # binaries, including header spelling, errno text and exit status.
        for body in (b"", b"unused=1"):
            env = {"CONTENT_TYPE": "application/x-www-form-urlencoded",
                   "CONTENT_LENGTH": str(len(body))}
            run = sp.run([qemu, "-L", root, "-0", name, link], input=body,
                         env=env, capture_output=True, timeout=5)
            require(run.returncode == 255 and run.stdout.startswith(b"Status: "),
                    f"entry failed {name}: {run.stderr[:100]!r}")
            answers[(name, body)] = run.stdout
    return answers


def startup_cost(root, native, small, qemu, work):
    """Like #27 measure.trace: count guest instructions, NOT elapsed cycles.

    Keep the interpreter and startup relocations. No POST body, service,
    session, command, network or system action. The side effects and exit
    status must still match with and without tracing.
    """
    cmd = [qemu, "-cpu", "cortex-a53", "-L", root, "-0", "cgi-exec"]
    env = {"CONTENT_TYPE": "application/x-www-form-urlencoded", "CONTENT_LENGTH": "0"}
    expected = b"Status: 400 Invalid form data\r\nContent-Type: text/plain\r\n\r\nInvalid form data\n"
    results = {}
    paths = [("stock", root / TARGET), ("shared", native), ("standalone", small)]
    for name, elf in paths:
        if not elf:
            continue

        def run(*options):
            result = sp.run([*cmd, *options, elf], env=env, input=b"", timeout=90,
                            capture_output=True)
            require(result.returncode == 255 and result.stdout == expected, "startup response")
            return result.stderr

        run()
        log = work / "guest.trace"
        counts = []
        for _ in range(2):
            run("-one-insn-per-tb", "-d", "exec,nochain", "-D", log)
            with log.open("rb") as f:
                counts.append(sum(line.startswith(b"Trace ") for line in f))
            log.unlink()
        calls = Counter(re.findall(r"^\d+ (\w+)\(", run("-strace").decode(), re.MULTILINE))
        require(min(counts) > 0 and calls["exit_group"] == 1, "QEMU trace format")
        results[name] = {"guest_instructions": counts, "guest_calls": dict(sorted(calls.items()))}
    return results


def packages(root):
    return {row[2:] for row in (root / "lib/apk/db/installed").read_text().splitlines()
            if row.startswith("P:")}


def check(host, image, base, native, small, qemu, work):
    apk = host / "bin/apk"
    mk = host / "bin/mksquashfs4"
    require(sha(host / "bin/.apk.bin") == SDK_APK and
            sha(host / "bin/.mksquashfs4.bin") == SDK_MK, "wrong SDK tools")
    require(sha(image) == ROOT_SHA, "expected released v0.4.1 root member")
    verify_elf(native, qemu)
    root = work / "root"
    sp.check_output([host / "bin/unsquashfs4", "-strict-errors", "-processors", "1",
                     "-d", root, "-excludes", image, "dev/console"])
    for f in (SERVER, TARGET, SELECTOR, COPY, "sbin/sysupgrade"):
        p = root / f
        require(not p.is_symlink() and p.resolve().is_relative_to(root), f)
    expected = packages(root)
    require(len(expected) == 165 and NAME not in expected, "wrong release inventory")
    old_upgrade = sha(root / "sbin/sysupgrade")
    helper, server = root / TARGET, root / SERVER
    oracle = applets(root, qemu)
    require(sha(helper) == STOCK_SHA, "wrong helper")
    shutil.copyfile(base, server)
    sizes = {"baseline": squash(mk, root, work / "baseline.sq")}
    package = build(host, root, native, work, qemu)
    info = sp.check_output([apk, "adbdump", package], text=True)
    require(f"  name: {NAME}\n" in info and "    - cgi-io=" in info and
            "    - uhttpd=" in info and "  arch: aarch64_cortex-a53\n" in info,
            "wrong package dependencies")
    # Keep a size-only Rust variant: no fallback files, no removal of a
    # package or library whose other consumers cannot be dropped.
    experiment = work / "experiment"
    shutil.copytree(root, experiment, symlinks=True)
    exp_helper, exp_server = experiment / TARGET, experiment / SERVER
    if small:
        verify_elf(small, qemu)
        shutil.copyfile(small, exp_helper)
        require(applets(experiment, qemu) == oracle, "standalone mismatch")
        sizes["standalone_only"] = squash(mk, experiment, work / "standalone.sq")
    shutil.copyfile(native, exp_server)
    exp_helper.unlink()
    exp_helper.hardlink_to(exp_server)
    require(applets(experiment, qemu) == oracle and
            not any(sha(p) == STOCK_SHA for p in experiment.rglob("*")
                    if not p.is_symlink() and p.is_file() and p.stat().st_size == 20571),
            "old CGI helper still present or Rust mismatch")
    sizes["rust_only"] = squash(mk, experiment, work / "rust.sq")

    def transact(action, what, program=apk):
        cmd = ["--arch", "aarch64_cortex-a53", "--sync=no", "--no-logfile",
               "--no-scripts", "--allow-untrusted"]
        if action == "add":
            cmd += ["--usermode", "--initdb"]
        offline(program, root, *cmd, action, what)

    # Real SDK transactions must never try wget. Separately, prove both
    # paths detect an invocation hidden by a successful package tool.
    # This fixture has no address, access to wget, or external inputs.
    control = work / "apk-negative"
    control.write_text('#!/bin/sh\nwget || :\nexit 0\n')
    control.chmod(0o700)
    for action, arg in [("add", package), ("del", NAME)]:
        try:
            transact(action, arg, control)
        except ValueError as err:
            require(str(err) == "apk attempted a repository download", "wrong rejection")
        else:
            raise ValueError(f"{action} accepted a hidden downloader invocation")

    transact("add", package)
    backup = root / COPY
    require(packages(root) == expected | {NAME} and sha(backup) == sha(helper) == STOCK_SHA,
            "installation not inert")
    # Test the exact script from the built package with only its four
    # absolute path definitions redirected to our private guest tree.
    script = (root / SELECTOR).read_text()
    for key in ("target", "stock", "server", "cgi"):
        match = f"\n{key}=/"
        require(script.count(match) == 1, "selector path seam changed")
        script = script.replace(match, f"\n{key}={shlex.quote(str(root))}/")

    def select(choice, *, reject=None, copy_only=False):
        trial = ("ln() { return 1; }\n" if copy_only else "") + script
        run = sp.run(["/bin/sh", "-c", trial, "selector", choice],
                     cwd=work, capture_output=True, timeout=10)
        expected = (0, b"") if reject is None else (1, reject.encode() + b"\n")
        require((run.returncode, run.stderr) == expected, (choice, expected, run.stderr[:100]))
        require(not list(helper.parent.glob("cgi-io.????????")), "selector left temporary entries")

    require(os.access(server, os.X_OK) and sha(server) == sha(base) != sha(native),
            "baseline must be a different executable")
    select("native", reject="Not the matching build")
    require(sha(helper) == STOCK_SHA, "unexpected baseline change")
    shutil.copyfile(native, server)
    select("native")
    require(helper.samefile(server) and sha(helper) == sha(native), "native not pinned")
    select("native")
    require(applets(root, qemu) == oracle, "selected applet mismatch")
    sizes["rust_fallback"] = squash(mk, root, work / "fallback.sq")
    # Simulate the canonical recovery tool's rename of the HTTP server.
    shutil.copy(base, work / "new")  # preserve the replacement's executable mode
    (work / "new").replace(server)
    require(os.access(server, os.X_OK) and sha(server) == sha(base)
            and not helper.samefile(server) and sha(helper) == sha(native),
            "incomplete HTTP replacement or CGI followed it")
    select("stock")
    select("stock")
    require(sha(helper) == STOCK_SHA and applets(root, qemu) == oracle, "C restore failed")
    shutil.copy(native, server)
    require(os.access(server, os.X_OK) and sha(server) == sha(native), "expected native server")
    saved_mode = server.stat().st_mode & 0o777
    server.chmod(saved_mode & ~0o111)
    select("native", reject="Not the matching build")
    require(sha(helper) == STOCK_SHA, "activated non-executable server")
    server.chmod(saved_mode)
    require(os.access(server, os.X_OK), "failed to restore executable mode")
    link = root / "www/cgi-bin/cgi-backup"
    link.unlink()
    select("native", reject="Unexpected CGI entry cgi-backup")
    link.symlink_to("../../usr/libexec/cgi-io")
    require(sha(helper) == STOCK_SHA, "activated without all links")
    select("native", copy_only=True)
    require(not helper.samefile(server) and sha(helper) == sha(native), "copy selection failed")
    select("stock")
    backup.write_bytes(b"fixture")
    select("native", reject="Invalid CGI recovery copy")
    require(sha(helper) == STOCK_SHA, "activated with invalid recovery copy")
    shutil.copyfile(helper, backup)
    helper.write_bytes(b"unexpected helper fixture")
    select("native", reject="Unexpected CGI helper; refusing to overwrite")
    require(helper.read_bytes() == b"unexpected helper fixture", "overwrote unknown helper")
    shutil.copyfile(backup, helper)
    transact("del", NAME)
    require(packages(root) == expected and not backup.exists() and not (root / SELECTOR).exists()
            and sha(helper) == STOCK_SHA and sha(root / "sbin/sysupgrade") == old_upgrade,
            "rollback drift")
    return {"startup": startup_cost(root, native, small, qemu, work),
            "root_sha256": ROOT_SHA, "sdk_apk_sha256": SDK_APK, "sdk_mksquashfs_sha256": SDK_MK,
            "elf_bytes": {k: v.stat().st_size for k, v in
                          (("httpd_before", base), ("httpd_after", native),
                           ("cgi_stock", helper), ("standalone", small)) if v},
            # Only compare the matched HTTP pair; upstream C has no section table.
            "section_bytes": {"httpd_before": sections(base), "httpd_after": sections(native)},
            "native_sha256": sha(native), "httpd_before_sha256": sha(base),
            "selector_apk_bytes": package.stat().st_size, "selector_apk_sha256": sha(package),
            "squashfs": sizes, "qemu_distinct_entries": len(oracle),
            "apk_offline": "empty repositories; query/add/del: 0 wget; masked add/del: rejected",
            "activation": "inactive/mismatch/enable/idempotent/server replacement/restore/"
                          "non-executable server/missing link/copy/bad backup/unknown helper/uninstall passed"}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("host", "image", "base", "native", "qemu"):
        parser.add_argument("--" + name, required=True, type=Path)
    parser.add_argument("--standalone", type=Path)
    a = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="cgi-io-package-") as tmp:
        result = check(a.host.resolve(), a.image.resolve(), a.base.resolve(), a.native.resolve(),
                       a.standalone, a.qemu.resolve(), Path(tmp))
        print(json.dumps(result, indent=2))
