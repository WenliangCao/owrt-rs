#!/usr/bin/env python3
"""Replay manual selection with the exact v0.4.1 shell and BusyBox applets."""
import argparse
from pathlib import Path
import shlex
import shutil
import subprocess as sp
import tempfile

from build import COPY, ENTRIES, HERE, SERVER, STOCK_SHA, TARGET, require, sha, verify_elf

BUSYBOX = "aeeda86015e809106a5d247fd8504ac45e01bde0711f4d80af60fc2885ee923a"


def replay(root, elf, qemu, work):
    busybox = root / "bin/busybox"
    require(sha(busybox) == BUSYBOX and sha(root / TARGET) == STOCK_SHA, "wrong release")
    verify_elf(elf, qemu)
    # No package transaction or write to the input root. Only disposable
    # copies in the private tree are eligible for a rename or removal.
    for source, dest in [(elf, SERVER), (root / TARGET, TARGET), (root / TARGET, COPY)]:
        path = work / dest
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(source, path)
    links = work / "www/cgi-bin"
    links.mkdir(parents=True)
    for entry in ENTRIES:
        name = "cgi-" + entry
        (links / name).symlink_to((root / "www/cgi-bin" / name).readlink())
    script = (HERE / "select.in").read_text().replace("@NATIVE@", sha(elf)).replace("@STOCK@", STOCK_SHA)
    for key in ("target", "stock", "server", "cgi"):
        match = f"\n{key}=/"
        require(script.count(match) == 1, "selector path seam changed")
        script = script.replace(match, f"\n{key}={shlex.quote(str(work))}/")
    # qemu-user is not binfmt_misc. Supply a runner for each external
    # applet, never a host replacement, and disallow fallback PATH search.
    env = {"Q": str(qemu), "R": str(root), "GUEST": str(busybox)}
    tools = "ln cp mv rm rmdir mktemp chmod readlink sha256sum".split()
    wrappers = "".join(f'{name}() {{ "$Q" -L "$R" "$GUEST" {name} "$@"; }}\n' for name in tools)
    script = script.replace("PATH=/bin:/usr/bin:/sbin:/usr/sbin", "PATH=/nonexistent")
    require("PATH=/nonexistent" in script, "unexpected PATH")
    helper = work / TARGET
    for choice, copy in [("native", False), ("native", False), ("stock", False),
                         ("native", True), ("stock", False)]:
        trial = wrappers + ("ln() { return 1; }\n" if copy else "") + script
        result = sp.run([qemu, "-L", root, busybox, "sh", "-c", trial, "selector", choice],
                        env=env, cwd=work, capture_output=True, timeout=90)
        require(not result.returncode, result.stderr[:180])
        require(sha(helper) == (sha(elf) if choice == "native" else STOCK_SHA), "wrong bytes")
        require(helper.samefile(work / SERVER) == (choice == "native" and not copy), "link mismatch")
        require(not list(helper.parent.glob("cgi-io.????????")), "selector temporary leaked")
    print(f"BusyBox: {BUSYBOX}; native: {sha(elf)}; hardlink/again/restore/copy/restore passed")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("root", "elf", "qemu"):
        p.add_argument("--" + name, type=Path, required=True)
    a = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="cgi-io-guest-") as work:
        replay(a.root.resolve(), a.elf.resolve(), a.qemu.resolve(), Path(work))
