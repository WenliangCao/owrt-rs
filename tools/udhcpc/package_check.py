"""Offline Filogic package, selector and compressed-size checks.

No host install, chroot, package scripts, init, client startup, network or
device access. Inspect the built payloads, then use the SDK's user-mode APK
against a temporary copy of the public v0.4.1 release database and root.
Never resolve a guest-absolute symlink on the host.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import tempfile

ROOT_SHA = "c45689d41e3de807aeefd69b91e5b479a5f6e0938053b91901e905670d8d7ec6"
BUSYBOX_SHA = "aeeda86015e809106a5d247fd8504ac45e01bde0711f4d80af60fc2885ee923a"
FUNCTIONS_SHA = "9517db82e694624559c41f3773f3f18bf5d3cd1b0ffc41bfb514fa2c08d08062"
CLIENT = "owrt-udhcpc"
SELECTOR = "owrt-udhcpc-use"
BIN = "usr/sbin/udhcpc-rs"
ALT = "lib/apk/packages/owrt-udhcpc-use.alternatives"
FROZEN = ["bin/busybox", "lib/functions.sh", "lib/netifd/proto/dhcp.sh",
          "lib/netifd/dhcp.script", "usr/share/udhcpc/default.script"]


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def extract(apk, packages, name, dependency, payload):
    [archive] = packages.glob(name + "-[0-9]*.apk")
    info = sp.check_output([apk, "adbdump", archive], text=True)
    require(f"  name: {name}\n" in info and "  arch: aarch64_cortex-a53\n" in info
            and f"    - {dependency}\n" in info and "    - libc\n" in info,
            f"unexpected APK metadata: {name}")
    stage = Path(name)
    stage.mkdir()
    sp.check_output([apk, "extract", "--allow-untrusted", "--no-chown",
                     "--destination", stage, archive])
    files = set()
    for path in stage.rglob("*"):
        require(not path.is_symlink(), "unexpected link")
        if not path.is_dir():
            require(path.is_file(), "not a regular file")
            files.add(str(path.relative_to(stage)))
    require(files == {f"lib/apk/packages/{name}.list", payload}, files)
    return stage, sorted(files), archive


def transact(apk, root, command, package):
    args = [apk, "--root", root, "--arch", "aarch64_cortex-a53",
            "--no-network", "--no-cache", "--sync=no", "--no-logfile",
            "--no-scripts", "--allow-untrusted"]
    if command == "add":
        args += ["--usermode", "--initdb"]
    sp.check_output([*args, command, package])


def apply(apk, root, stage, files, archive):
    for name in files:
        dest = root / name
        require(not os.path.lexists(dest) and dest.parent.resolve().is_relative_to(root),
                f"would replace a release file: {name}")
    transact(apk, root, "add", archive)
    for name in files:
        require(sha(root / name) == sha(stage / name), f"installation mismatch: {name}")


def probe(root, target, args, expected):
    require(os.readlink(root / "sbin/udhcpc") == target, "selector mismatch")
    executable = root / {"../bin/busybox": "bin/busybox", "/bin/busybox": "bin/busybox",
                         "/" + BIN: BIN}[target]
    run = sp.run(["qemu-aarch64", "-0", "udhcpc", "-L", root, executable, *args],
                 capture_output=True, timeout=5)
    require(run.returncode == expected, f"guest exit {run.returncode}")
    return run.stdout + run.stderr


def squash(tool, root, filename):
    # Same 256 KiB XZ settings as ImageBuilder, fixed mtimes for A/B.
    sp.check_output([tool, root, filename, "-nopad", "-noappend", "-root-owned",
                     "-comp", "xz", "-Xpreset", "9", "-Xe", "-Xlc", "0", "-Xlp", "2",
                     "-Xpb", "2", "-b", "256k", "-no-xattrs", "-processors", "1",
                     "-repro-time", "0"], env={k: v for k, v in os.environ.items()
                                              if k != "SOURCE_DATE_EPOCH"})
    return Path(filename).stat().st_size


def check(sdk, sq):
    require(sha(sq) == ROOT_SHA, "expected the v0.4.1 release root member")
    host = sdk / "staging_dir/host/bin"
    packages = sdk / "bin/packages/aarch64_cortex-a53/base"
    root = Path.cwd() / "fs"
    require(not any(c.isspace() for c in str(root)), "OpenWrt expects no spaces in staging root")
    sp.check_output([host / "unsquashfs4", "-strict-errors", "-processors", "1",
                     "-d", root, "-excludes", sq, "dev/console"])
    old = {f: sha(root / f) for f in FROZEN}
    require(old["bin/busybox"] == BUSYBOX_SHA and old["lib/functions.sh"] == FUNCTIONS_SHA,
            "unexpected release files")
    source = (root / "lib/functions.sh").read_text()
    start = source.index("update_alternatives() {")
    function = source[start:source.index("\n}\n", start) + 3]

    def select(action):
        sp.check_output(["/bin/sh", "-ec", function + f"update_alternatives {action} {SELECTOR}"],
                        env={"IPKG_INSTROOT": str(root), "PATH": "/usr/bin:/bin"})

    before = squash(host / "mksquashfs4", root, "before.sq")
    stock = probe(root, "../bin/busybox", ["--help"], 0)
    require(b"BusyBox v1.37.0" in stock, "not the stock applet")
    apk = host / "apk"
    db = root / "lib/apk/db/installed"
    def installed():
        return {row[2:] for row in db.read_text().splitlines() if row.startswith("P:")}

    packages_before = installed()
    require(len(packages_before) == 165 and "busybox" in packages_before, "release inventory")
    client, files, archive = extract(apk, packages, CLIENT, "busybox>=1.37.0-r6", BIN)
    apply(apk, root, client, files, archive)
    require(installed() == packages_before | {CLIENT}, "unexpected dependency changes")
    require(probe(root, "../bin/busybox", ["--help"], 0) == stock, "inert package changed applet")
    selector, switches, extra = extract(host / "apk", packages, SELECTOR, CLIENT, ALT)
    require((selector / ALT).read_text().split() == ["200:/sbin/udhcpc:/" + BIN],
            "bad selector metadata")
    apply(apk, root, selector, switches, extra)
    require(installed() == packages_before | {CLIENT, SELECTOR}, "missing selector")
    select("install")
    require(b"/usr/share/udhcpc/default.script" in probe(root, "/" + BIN, ["--help"], 0),
            "candidate help did not run")
    require(b"started" not in probe(root, "/" + BIN, ["-ieth0.7", "-O255"], 1),
            "preflight ran transport")
    after = squash(host / "mksquashfs4", root, "after.sq")
    select("remove")
    transact(apk, root, "del", SELECTOR)
    require(installed() == packages_before | {CLIENT} and not (root / ALT).exists(),
            "selector removal changed client")
    require(probe(root, "/bin/busybox", ["--help"], 0) == stock, "failed to restore BusyBox")
    transact(apk, root, "del", CLIENT)
    require(installed() == packages_before and not (root / BIN).exists(), "rollback failed")
    require(probe(root, "/bin/busybox", ["--help"], 0) == stock, "no applet after rollback")
    require({f: sha(root / f) for f in FROZEN} == old, "modified upstream files")
    return {"root_sha256": ROOT_SHA, "apk_bytes": {CLIENT: archive.stat().st_size,
                                                    SELECTOR: extra.stat().st_size},
            "apk_inventory": [165, 166, 167, 166, 165],
            "elf_bytes": (client / BIN).stat().st_size, "elf_sha256": sha(client / BIN),
            "squashfs_proxy_bytes": {"stock": before, "selected": after, "delta": after - before},
            "selector": ["../bin/busybox", "../bin/busybox", "/" + BIN, "/bin/busybox"],
            "preserved": old}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sdk", type=Path)
    parser.add_argument("sq", type=Path)
    args = parser.parse_args()
    sdk, squashfs = args.sdk.resolve(), args.sq.resolve()
    # apk rejects volatile tmpfs roots. Use a disposable directory under
    # the caller's working directory, not /tmp or a real system database.
    with tempfile.TemporaryDirectory(prefix="udhcpc-apk-", dir=Path.cwd()) as work:
        os.chdir(work)
        try:
            result = check(sdk, squashfs)
        finally:
            os.chdir(Path(work).parent)
    print(json.dumps(result, indent=2, sort_keys=True))
