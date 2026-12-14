"""Offline upgrade, ownership, archive, alternative and fallback checks."""
import json
import lzma
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile

from lab import APPLETS, BASE, PROJECT
from images import ADD, guarded_apk, inventory, recovery, sample, scripts, squash
sys.path.insert(0, str(PROJECT / "packaging/kmodloader"))
from ubox_profile import (BACKUP, CLI, CONTROL, DSO, META, MODULE, ORIGINAL, PROFILES, SELECTOR,
                          SWITCH, UBOX, UCI, build, digest, require)

PKG = Path("lib/apk/packages")
CONF = Path("etc/modules.conf")


def local(host, root, *args):
    return guarded_apk(host, root, "--repositories-file", "/dev/null", *args)


def verify_links(root):
    for applet in APPLETS[1:]:
        require(os.readlink(root / "sbin" / applet) == "/sbin/kmodloader", f"alternative {applet}")


def alternatives(root):
    # Exercise just the release's update_alternatives function in an isolated
    # offline prefix. Never run package hooks or change system alternatives.
    script = (root / "lib/functions.sh").read_text()
    action = script[script.index("update_alternatives() {"):script.index("default_postinst() {")]
    for op, destination in (("remove", "/bin/busybox"), ("install", "/sbin/kmodloader")):
        result = sp.run(["/bin/sh"], input=action + f"\nupdate_alternatives {op} ubox\n",
                        text=True, env={"IPKG_INSTROOT": str(root), "PATH": "/usr/bin:/bin"},
                        check=True, capture_output=True)
        require(result.stdout.count("add alternative: ") == 5, "unexpected link count")
        for applet in APPLETS[1:]:
            require(os.readlink(root / "sbin" / applet) == destination, "alternative mismatch")


def validate(host, stock, root, before, mode):
    controls, ubox = PROFILES[mode]
    enabled, fallback = mode != "baseline", mode == "fallback"
    paths = inventory(root)
    allowed = {
        Path("etc/apk/world"), Path("lib/apk/db/installed"), Path("lib/apk/db/scripts.tar.gz"),
        UCI, META / "release.json", META / "rust.sha256",
    }
    if enabled:
        allowed.update((CLI, MODULE, PKG / "ubox.list"))
        allowed.update((ORIGINAL, BACKUP, SWITCH, SELECTOR) if fallback else (DSO,))
    changes = {p for p in paths.keys() | before.keys() if paths.get(p) != before.get(p)}
    require(changes <= allowed, f"unrelated changes: {sorted(changes - allowed)}")
    require(scripts(root) == scripts(stock), "regressed lifecycle")
    db = (root / "lib/apk/db/installed").read_text()
    require(db.count("\nP:") == 165, "wrong closure size")
    block, = [b for b in db.split("\n\n") if "\nP:ubox\n" in b]
    require("\np:ubox-any\n" in block, "missing provider")
    for path in (CLI, MODULE, UCI, CONF, PKG / "ubox.alternatives", PKG / "ubox.conffiles"):
        owner = f"{CONTROL}-{controls}" if path == UCI else f"{UBOX}-{ubox}"
        info = local(host, root, "info", "--who-owns", "/" + str(path))
        require("owned by " + owner in info, "wrong owner: " + info)
    for name in ("rust.sha256", "stock.sha256"):
        for row in (root / META / name).read_text().splitlines():
            sha, path = row.split()
            require(digest(root / path.lstrip("/")) == sha, f"manifest drift: {path}")
    if enabled and not fallback:
        require("libvalidate.so" not in db and not (root / DSO).exists(), "unexpected legacy DSO")
        removed = {digest(stock / p) for p in (MODULE, CLI, DSO)}
        require(not any(h in removed for _, h in paths.values()), "legacy payload remains")
    for path in (ORIGINAL, BACKUP, SWITCH, SELECTOR):
        require((root / path).exists() == fallback, f"unexpected fallback payload {path}")
    verify_links(root)
    require((root / MODULE).samefile(root / CLI) == (mode in ("fallback", "native-only")),
            "ubox hard links")
    require(not (root / MODULE).samefile(root / UCI), "cross-owner hard link")
    return len(changes)


def restore(root, qemu):
    # No real insmod/rmmod under user-mode QEMU. The actual loader binaries
    # are exercised under the separate full-system guest.
    known = {digest(root / MODULE), digest(root / ORIGINAL)}
    def integrity(_qemu, _root, path):
        require(digest(path) in known and os.access(path, os.X_OK), "unexpected loader after switch")
    clean = root / "sbin/uci-original"
    shutil.copy2(root / UCI, clean)
    recovery(root, qemu, cli=MODULE, backup=ORIGINAL, selector=SWITCH,
             provider=Path("lib/libubox.so.20260213"), verify=integrity)
    require(digest(root / CLI) == digest(clean), "loader rollback replaced validation")
    clean.replace(root / UCI)
    recovery(root, qemu)
    require(digest(root / MODULE) == digest(root / ORIGINAL), "validation reactivated native loader")
    verify_links(root)


def private(work):
    for validation in ("n", "y"):
        for kmod in ("n", "y"):
            scratch = work / f"private-{validation}{kmod}"
            scratch.mkdir()
            for filename in ("rules.mk", "package.mk"):
                (scratch / filename).touch()
            binary = work / "release/kmodloader"
            sp.run(["make", "-s", "-f", PROJECT / "tools/validation/package.mk", "probe",
                    f"SCRATCH={scratch}", f"INPUT={binary}", f"CONFIG_OWRT_UCI_VALIDATION={validation}",
                    f"CONFIG_OWRT_UCI_KMODLOADER={kmod}"], cwd=PROJECT / "packaging/openwrt/owrt-uci",
                   check=True)
            compile_cmd = (scratch / "compile.txt").read_text()
            require(("--features validation" in compile_cmd) == (validation == "y"), "validation feature")
            require(("--features kmodloader" in compile_cmd) == (kmod == "y"), "loader feature")
            require(next((scratch / "build").glob("*/uci/src/kmod/mod.rs")).is_file(), "omitted source")
            root = scratch / "out"
            for app in ("validate_data", *APPLETS):
                target = root / "usr/libexec/owrt-uci" / app
                enabled = validation == "y" if app == "validate_data" else kmod == "y"
                require(target.exists() == enabled and not (root / "sbin" / app).exists(), "activation")
                if enabled:
                    require(target.samefile(root / "usr/sbin/uci-rs"), "duplicated private payload")


def profiles(work, stock, host, qemu, before):
    release = work / "release"
    require(digest(release / "baseline") == digest(release / "default"), "default binary changed")
    private(work)
    report = {}
    for mode in PROFILES:
        packages = build(stock, host, release, work / ("apk-" + mode), mode, BASE)
        with tempfile.TemporaryDirectory(prefix="module-apk-", dir=PROJECT.parent) as temp:
            root = Path(temp) / "root"
            sp.run(["cp", "-a", stock, root], check=True)
            print(local(host, root, *ADD, *packages), end="")
            changed = validate(host, stock, root, before, mode)
            sample(qemu, root, root / CLI)
            size = squash(root, work, mode, separate_owners=True)
            extracted = work / (mode + "-unpacked")
            verify_links(extracted)
            for path in (CONF, MODULE, CLI, UCI, ORIGINAL, SWITCH, SELECTOR):
                if (root / path).is_file():
                    require(digest(extracted / path) == digest(root / path), "archive data mismatch")
            require((extracted / MODULE).samefile(extracted / CLI) == (mode in ("fallback", "native-only")),
                    "archive loader links")
            require(not (extracted / MODULE).samefile(extracted / UCI), "cross-owner archive link")
            report[mode] = {
                "changed_paths": changed, "squashfs": size,
                "apk_bytes": {p.name: p.stat().st_size for p in packages},
                "loader": {"bytes": (root / MODULE).stat().st_size,
                           "xz6": len(lzma.compress((root / MODULE).read_bytes(), preset=6)),
                           "sha256": digest(root / MODULE)}}
            print(mode, json.dumps(report[mode], sort_keys=True), flush=True)
            alternatives(root)
            if mode == "fallback":
                restore(root, qemu)
    # A user-edited conffile must survive both package upgrades.
    with tempfile.TemporaryDirectory(prefix="module-upgrade-", dir=PROJECT.parent) as temp:
        root = Path(temp) / "root"
        sp.run(["cp", "-a", stock, root], check=True)
        changed = (stock / CONF).read_bytes() + b"\n# local policy\nblacklist synthetic\n"
        (root / CONF).write_bytes(changed)
        for mode in ("baseline", "fallback", "native-only"):
            files = sorted((work / ("apk-" + mode)).glob("*.apk"))
            local(host, root, *ADD, *files)
            require((root / CONF).read_bytes() == changed, "operator configuration overwritten")
            if mode != "baseline":
                require(digest(root / "etc/modules.conf.apk-new") == digest(stock / CONF), "bad apk-new")
            verify_links(root)
    return report
