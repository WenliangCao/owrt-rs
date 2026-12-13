"""Build the offline patched C oracle from pinned source archives, never a live client."""

import hashlib
from pathlib import Path
import re
import shutil
import subprocess as sp
import sys

HERE = Path(__file__).resolve().parent
BB = "3311dff32e746499f4df0d5df04d7eb396382d7e108bb9250e7b519b837043a4"
OW = "f5ff8258572a82df960470608ceb025655a42bc94b8e7e2a77a4373db46263d9"
HASHES = {
    "dhcpc.c": "b5d78603701caeeb978d5db3abc3161b0c3020d92840e367c1a913127dec2c24",
    "common.c": "7eb68578a708b228ec8eba5ee031f982780996715702a146b48c45d1d564466a",
    "packet.c": "1e9cbce4fefd9373a5b4ab0444db427f75b2c4c151ce1b119a171bacd0e6189b",
    "domain_codec.c": "04890eb7bbeaa8f4d1ddfd01110f07fac6add59591ff8c86b704f897ab306560",
}


def check(path, expected):
    if hashlib.sha256(path.read_bytes()).hexdigest() != expected:
        raise ValueError(f"source mismatch: {path.name}")


def before(file, anchor, text):
    src = file.read_text()
    if src.count(anchor) != 1:
        raise ValueError(f"unexpected anchor count: {anchor}")
    file.write_text(src.replace(anchor, text + "\n" + anchor))


def build(bb, ow, out, *, cross="", meter=None):
    check(bb, BB)
    check(ow, OW)
    out.mkdir()
    prefix = "openwrt-25.12.6/package/utils/busybox"
    sp.run(["tar", "-xf", str(ow), "-C", out, prefix], check=True)
    sp.run(["tar", "-xf", str(bb), "-C", out], check=True)
    pkg, root = out / prefix, out / "busybox-1.37.0"
    dhcp = root / "networking/udhcp"
    for patch in sorted((pkg / "patches").glob("*.patch")):
        sp.run(["patch", "--batch", "-s", "-p1"], cwd=root, input=patch.read_bytes(), check=True)
    for name, digest in HASHES.items():
        check(dhcp / name, digest)
    for name in ("replay.h", "output.h"):
        shutil.copyfile(HERE / name, dhcp / name)
    before(dhcp / "dhcpc.c", "#ifndef PACKET_AUXDATA", '#include "replay.h"')
    before(dhcp / "dhcpc.c", "static void perform_release(",
           "#define change_listen_mode(mode) (client_data.listen_mode = (mode))")
    before(dhcp / "dhcpc.c", "int udhcpc_main(int argc, char **argv)", """
#define udhcp_recv_kernel_packet(p, fd) fixture_recv(p)
#define d4_recv_raw_packet(p, fd) fixture_recv(p)
#define client_background() puts("background")
""")
    before(dhcp / "packet.c", "int FAST_FUNC udhcp_send_raw_packet(", '#include "output.h"')
    # Only the applet under test. OpenWrt's global applet table is not a
    # substitute for this profile, nor do we price its omitted dispatch.
    # Logging is stubbed for both clients, so do not select a second applet
    # to pull in the hidden FEATURE_SYSLOG switch.
    config = (pkg / "Config-defaults.in").read_text()
    keys = ("HAVE_DOT_CONFIG LONG_OPTS SHOW_USAGE FEATURE_VERBOSE_USAGE LFS FEATURE_PIDFILE "
            "UDHCPC UDHCPC_DEFAULT_SCRIPT UDHCPC_DEFAULT_INTERFACE "
            "UDHCP_DEBUG UDHCPC_SLACK_FOR_BUGGY_SERVERS FEATURE_UDHCP_RFC3397").split()
    wanted = []
    for key in keys:
        match = re.search(rf"^config BUSYBOX_DEFAULT_{key}\n[^\n]+\n\s+default (.+)$", config, re.M)
        if not match:
            raise ValueError(f"missing config: {key}")
        wanted.append(f"CONFIG_{key}={match[1]}")
    # Kconfig's "allno" default selects ash via the /bin/sh choice.
    # Make the single-applet profile explicit instead.
    wanted.extend(["CONFIG_SH_IS_NONE=y", "# CONFIG_SH_IS_ASH is not set"])
    make = ["make", "-j2", "LDLIBS=", f"CROSS_COMPILE={cross}", "EXTRA_CFLAGS=-Os -flto",
            "EXTRA_LDFLAGS=-Os -flto", "SKIP_STRIP=y"]
    if meter:
        # EXTRA_LDFLAGS is also used for ld -r on each intermediate.
        # Add the counter object exactly once, at the executable link.
        file = root / "Makefile"
        needle = '"$(LDFLAGS) $(EXTRA_LDFLAGS)"'
        src = file.read_text()
        if src.count(needle) != 1:
            raise ValueError("unexpected link flags")
        file.write_text(src.replace(needle, '"$(LDFLAGS) $(EXTRA_LDFLAGS) $(METER_LDFLAGS)"'))
        make.append(f"METER_LDFLAGS={meter}")
    if cross:
        # Plain binutils ar on this SDK does not register LTO symbols.
        make += [f"AR={cross}gcc-ar", f"NM={cross}gcc-nm", f"RANLIB={cross}gcc-ranlib"]
    with (out / "build.log").open("wb") as log:
        sp.run(make + ["allnoconfig"], cwd=root, stdout=log, stderr=sp.STDOUT, check=True)
        config_file = root / ".config"
        provided = {s.removeprefix("# ").split(" ")[0].split("=")[0] for s in wanted}
        base = [s for s in config_file.read_text().splitlines()
                if s.removeprefix("# ").split(" ")[0].split("=")[0] not in provided]
        config_file.write_text("\n".join(base + wanted) + "\n")
        sp.run(make + ["oldconfig"], cwd=root, stdout=log, stderr=sp.STDOUT,
               check=True, input=b"\n" * 2500)
        actual = set((root / ".config").read_text().splitlines())
        forbidden = ("FEATURE_UDHCPC_ARPING", "FEATURE_UDHCPC_SANITIZEOPT", "FEATURE_UDHCP_PORT",
                     "FEATURE_UDHCP_8021Q", "FEATURE_SYSLOG_INFO", "NOMMU", "UDHCPC6", "SHELL_ASH")
        if set(wanted) - actual or any(f"CONFIG_{key}=y" in actual for key in forbidden):
            raise ValueError(f"config mismatch: {set(wanted) - actual}")
        sp.run(make, cwd=root, stdout=log, stderr=sp.STDOUT, check=True)
    binary = out / "udhcpc"
    shutil.copyfile(root / "busybox", binary)
    binary.chmod(0o700)
    # Fail closed if a new path starts pulling in a transport or shell action.
    symbols = sp.check_output([cross + "nm", "-Du", binary], text=True)
    if re.search(r"\b(socket|connect|sendto|recvmsg|fork|execve|posix_spawn|system)(@|\b)", symbols):
        raise ValueError("unexpected operational boundary in offline oracle")
    return binary


if __name__ == "__main__":
    print(build(*map(lambda p: Path(p).resolve(), sys.argv[1:])))
