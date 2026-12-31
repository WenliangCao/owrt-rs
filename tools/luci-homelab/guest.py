#!/usr/bin/env python3
"""Boot a disposable LuCI guest from the public v0.4.1 AX3000T root.

The guest has no disk and no physical device. QEMU user networking is
restricted to a loopback host forward so a browser can reach the real guest
uhttpd without giving the guest an outbound network. The only login is the
synthetic root account with an empty password inside this RAM guest.
"""

import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import stat
import subprocess
import sys
import time
import urllib.request


ROM_SHA256 = "e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38"
KERNEL_SHA256 = "2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0"
ROM_NAME = "openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin"
KERNEL_NAME = "openwrt-25.12.6-armsr-armv8-generic-kernel.bin"
KERNEL_URL = "https://downloads.openwrt.org/releases/25.12.6/targets/armsr/armv8/" + KERNEL_NAME
LUCI_VERSION = "26.288.56989~75a306d"
HTTP_PORT = 8080
WIRELESS_MODULES_CONFIG = b"""# Opt-in luci-homelab offline wireless profile.
blacklist cfg80211
blacklist mac80211
"""
MAX_WIRELESS_CONFIG = 64 * 1024


INIT = r'''#!/bin/sh
[ "$$" = 1 ] || exit 99
export PATH=/bin:/sbin:/usr/bin:/usr/sbin
exec </dev/null >/dev/console 2>&1
echo "GUEST_INIT disposable luci-homelab"

mount -t proc proc /proc || exit 10
mount -t sysfs sysfs /sys || exit 11
mkdir -p /tmp/run/ubus /tmp/run/rpcd /tmp/lock /tmp/log /tmp/state \
  /tmp/.uci /tmp/initd /tmp/resolv.conf.d /tmp/hosts /tmp/luci-sessions \
  /tmp/luci-modulecache /tmp/luci-indexcache

# This RAM-only guest deliberately uses the public synthetic login.
[ -f /etc/shadow ] || : >/etc/shadow
awk -F: 'BEGIN { OFS=":" } $1=="root" { $2=""; print; next } { print }' \
  /etc/shadow >/etc/shadow.lab
chmod 600 /etc/shadow.lab
mv /etc/shadow.lab /etc/shadow

echo Atlas >/proc/sys/kernel/hostname 2>/dev/null || hostname Atlas 2>/dev/null || true
echo UTC0 >/etc/TZ
/sbin/uci -q set luci.main.lang='zh-cn'
/sbin/uci -q commit luci
# ROUTE_PROVIDER

wait_for() {
  n=0
  until "$@" >/dev/null 2>&1; do
    n=$((n + 1))
    [ "$n" -le 60 ] || { echo "GUEST_TIMEOUT $*"; exit 20; }
    sleep 1
  done
}

/sbin/ubusd >/tmp/log/ubusd.log 2>&1 &
wait_for test -S /var/run/ubus/ubus.sock
# LOG_FIXTURE
/sbin/procd -I /tmp/initd >/tmp/log/procd.log 2>&1 &
wait_for ubus call service list
/sbin/netifd >/tmp/log/netifd.log 2>&1 &
wait_for ubus call network.interface dump
/sbin/rpcd -s /var/run/ubus/ubus.sock -t 30 >/tmp/log/rpcd.log 2>&1 &
wait_for ubus list session
wait_for ubus list uci

# The browser-only NIC is not in UCI. It has no default route and SLIRP is
# restricted, so only the host-to-guest loopback forward can reach this port.
eth=
for d in /sys/class/net/eth*; do
  [ -e "$d" ] && eth=${d##*/} && break
done
if [ -z "$eth" ]; then
  for d in /sys/class/net/*; do
    n=${d##*/}
    case "$n" in lo|br-lan) ;; *) eth=$n; break ;; esac
  done
fi
[ -z "$eth" ] || {
  ip link set "$eth" up
  ip addr add 10.0.2.15/24 dev "$eth" 2>/dev/null || true
}

# This guest replaces rcS. Start the staged sampler just as rcS would.
if [ -x /etc/rc.d/S99luci-wan-history ]; then
  /etc/rc.d/S99luci-wan-history boot
fi
/usr/sbin/uhttpd -f -p 0.0.0.0:8080 -h /www -x /cgi-bin -u /ubus \
  >/tmp/log/uhttpd.log 2>&1 &
wait_for wget -q -O /dev/null http://127.0.0.1:8080/

echo "GUEST_READY http=127.0.0.1:8080"
while :; do sleep 3600; done
'''


LOG_FIXTURES = {
    "none": "",
    "ring": r'''
/sbin/logd >/tmp/log/logd.log 2>&1 &
has_log() { ubus list log | grep -qx log && test -S /dev/log; }
wait_for has_log
logger -t timeline -p daemon.notice 'fixture: <x> and ampersand &'
logger -t timeline -p user.err 'fixture: second record'
''',
    "file": r'''
printf '%s\n' 'fixture: line with <x> and ampersand &' >/tmp/view.log
uci -q set system.@system[0].log_file=/tmp/view.log || exit 22
''',
}


class Archive:
    """Small deterministic newc writer with root ownership and no host mounts."""

    def __init__(self):
        self.data = bytearray()
        self.names = set()
        self.inode = 0

    def add(self, name, mode, body=b"", dev=(0, 0)):
        name = name.lstrip("/")
        if name in self.names:
            return
        if "/" in name:
            self.add(name.rsplit("/", 1)[0], stat.S_IFDIR | 0o755)
        self.names.add(name)
        self.inode += 1
        raw = os.fsencode(name) + b"\0"
        size = 0 if stat.S_ISDIR(mode) or stat.S_ISCHR(mode) else len(body)
        fields = (
            self.inode,
            mode & 0xffffffff,
            0,
            0,
            2 if stat.S_ISDIR(mode) else 1,
            0,
            size,
            0,
            0,
            dev[0],
            dev[1],
            len(raw),
            0,
        )
        self.data.extend(b"070701" + b"".join(f"{v:08x}".encode() for v in fields))
        for part in (raw, body if size else b""):
            self.data.extend(part)
            self.data.extend(b"\0" * (-len(self.data) % 4))

    def finish(self):
        self.add("TRAILER!!!", 0)
        return bytes(self.data)


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def verify(path, expected):
    if not path.is_file() or sha256(path) != expected:
        raise SystemExit(f"checksum mismatch or missing file: {path}")


def download(url, destination, expected):
    if destination.is_file():
        verify(destination, expected)
        return
    destination.parent.mkdir(parents=True, exist_ok=True)
    part = destination.with_name(destination.name + ".part")
    try:
        with urllib.request.urlopen(url, timeout=60) as response, part.open("wb") as output:
            shutil.copyfileobj(response, output, 1024 * 1024)
        verify(part, expected)
        part.replace(destination)
    finally:
        if part.exists():
            part.unlink()


def prepare(args):
    work = args.work.resolve()
    downloads = work / "downloads"
    unpack = work / "rom-unpack"
    root = work / "rom-v041"
    downloads.mkdir(parents=True, exist_ok=True)
    unpack.mkdir(parents=True, exist_ok=True)
    rom = downloads / ROM_NAME
    kernel = downloads / KERNEL_NAME
    if not rom.exists():
        if not args.rom_url:
            raise SystemExit("--rom-url is required for the first public ROM download")
        download(args.rom_url, rom, ROM_SHA256)
    verify(rom, ROM_SHA256)
    download(args.kernel_url, kernel, KERNEL_SHA256)
    if root.exists():
        print(root)
        return
    subprocess.run(["tar", "-xf", str(rom), "-C", str(unpack)], check=True)
    squash = unpack / "sysupgrade-xiaomi_mi-router-ax3000t" / "root"
    if not squash.is_file():
        raise SystemExit("sysupgrade root image missing")
    unsquashfs = args.unsquashfs or shutil.which("unsquashfs4")
    if not unsquashfs:
        raise SystemExit("pass --unsquashfs for the native unsquashfs4 tool")
    subprocess.run(["sudo", unsquashfs, "-no-progress", "-d", str(root), str(squash)], check=True)
    subprocess.run(["sudo", "chown", "-R", f"{os.getuid()}:{os.getgid()}", str(root)], check=True)
    installed = (root / "lib/apk/db/installed").read_text()
    if f"P:luci-base\nV:{LUCI_VERSION}\n" not in installed:
        raise SystemExit("public root does not contain the pinned LuCI assets")
    print(root)


def collect(root, skip_runtime):
    entries = []

    def walk(base, prefix):
        with os.scandir(base) as iterator:
            children = sorted(iterator, key=lambda item: item.name)
        for item in children:
            rel = f"{prefix}/{item.name}" if prefix else item.name
            if not prefix and skip_runtime and item.name in {"proc", "sys", "dev"}:
                continue
            info = item.stat(follow_symlinks=False)
            if stat.S_ISDIR(info.st_mode):
                entries.append((rel, item.path, info.st_mode, None))
                walk(item.path, rel)
            elif stat.S_ISREG(info.st_mode):
                entries.append((rel, item.path, info.st_mode, None))
            elif stat.S_ISLNK(info.st_mode):
                entries.append((rel, item.path, info.st_mode, os.readlink(item.path)))
    walk(root, "")
    return entries


def add_entry(archive, entry):
    rel, path, mode, link = entry
    if stat.S_ISLNK(mode):
        archive.add(rel, mode, os.fsencode(link))
    elif stat.S_ISREG(mode):
        archive.add(rel, mode, Path(path).read_bytes())
    elif stat.S_ISDIR(mode):
        archive.add(rel, mode)


def accepted_wireless_config(overlays):
    """Accept UCI only from the effective overlay carrying the exact blacklist.

    The first overlay from the end that supplies either path decides precedence.
    Both must be regular files in that same overlay, and modules.conf must match
    WIRELESS_MODULES_CONFIG byte for byte. Every other case keeps wireless empty
    so the unrelated QEMU kernel cannot load Filogic wireless modules.
    """
    for overlay in reversed(overlays):
        wireless = overlay / "etc/config/wireless"
        modules = overlay / "etc/modules.conf"
        present = any(os.path.lexists(path) for path in (wireless, modules))
        if not present:
            continue
        if (
            wireless.is_symlink()
            or modules.is_symlink()
            or not wireless.is_file()
            or not modules.is_file()
        ):
            return b""
        try:
            if modules.stat().st_size != len(WIRELESS_MODULES_CONFIG):
                return b""
            if modules.read_bytes() != WIRELESS_MODULES_CONFIG:
                return b""
            if wireless.stat().st_size > MAX_WIRELESS_CONFIG:
                return b""
            body = wireless.read_bytes()
            return body if b"\0" not in body else b""
        except OSError:
            return b""
    return b""


IP_TINY_FILES = ("packages.adb", "ip-tiny-6.18.0-r2.apk")
IP_TINY_INIT = r'''
# Run only inside this RAM guest, before the menu is first resolved. Use
# the installed OpenWrt keys and signed index, never an unsigned local APK.
echo /route-repo/packages.adb >/tmp/route.repositories
apk --no-network verify /route-repo/packages.adb || exit 24
apk --no-network --repositories-file /tmp/route.repositories --no-scripts add ip-tiny=6.18.0-r2 || exit 25
test -x /usr/libexec/ip-tiny && ln -sf /usr/libexec/ip-tiny /sbin/ip || exit 26
for family in -4 -6; do
  /sbin/ip "$family" -j rule show | grep -q '^\[' || exit 27
done
echo 'GUEST_PROVIDER ip-tiny 6.18.0-r2'
'''


def build_guest(work, fixtures, overlays, log_source="none", ip_tiny_repo=None):
    root = work / "rom-v041"
    if not root.is_dir():
        raise SystemExit(f"missing public root {root}; run prepare first")
    for path in (root, fixtures, *overlays):
        if not path.is_dir():
            raise SystemExit(f"missing directory: {path}")
    wireless_config = accepted_wireless_config(overlays)

    latest_overlay = {}
    for overlay in overlays:
        for entry in collect(overlay, False):
            latest_overlay[entry[0]] = entry
    ordered_overlays = sorted(
        latest_overlay.values(),
        key=lambda entry: (entry[0].count("/"), not stat.S_ISDIR(entry[2]), entry[0]),
    )
    overlay_files = {entry[0] for entry in ordered_overlays if not stat.S_ISDIR(entry[2])}

    fixture_paths = {
        "init",
        "etc/TZ",
        "etc/board.json",
        "etc/config/system",
        "etc/config/dhcp",
        "etc/config/network",
        "etc/config/firewall",
        "etc/config/wireless",
        "tmp/dhcp.leases",
    }
    blocked_base = overlay_files | fixture_paths
    archive = Archive()
    for entry in collect(root, True):
        if entry[0] not in blocked_base:
            add_entry(archive, entry)
    for entry in ordered_overlays:
        if entry[0] not in fixture_paths:
            add_entry(archive, entry)

    def fixture(name, body, mode=0o600):
        archive.add(name, stat.S_IFREG | mode, body)

    fixture("etc/board.json", (fixtures / "board.json").read_bytes(), 0o644)
    fixture("etc/config/network", (fixtures / "network").read_bytes())
    fixture("etc/config/firewall", (fixtures / "firewall").read_bytes())
    fixture("etc/config/wireless", wireless_config)
    fixture("etc/config/system", b"config system\n\toption hostname 'Atlas'\n\toption timezone 'GMT0'\n\toption zonename 'UTC'\n")
    base_dhcp = (root / "etc/config/dhcp").read_bytes()
    fixture("etc/config/dhcp", base_dhcp + (fixtures / "dhcp.append").read_bytes())
    fixture("tmp/dhcp.leases", (fixtures / "dhcp.leases").read_bytes(), 0o644)
    fixture("etc/TZ", b"UTC0\n", 0o644)
    init = INIT.replace("# LOG_FIXTURE", LOG_FIXTURES[log_source])
    if ip_tiny_repo is not None:
        if "route-repo" in archive.names:
            raise SystemExit("route-repo is reserved for the offline ip-tiny repository")
        for name in IP_TINY_FILES:
            package = ip_tiny_repo / name
            if package.is_symlink() or not package.is_file():
                raise SystemExit(f"missing regular file: {package}")
            fixture(f"route-repo/{name}", package.read_bytes(), 0o644)
        init = init.replace("# ROUTE_PROVIDER", IP_TINY_INIT)
    fixture("init", init.encode(), 0o755)

    for name, dev, mode in (
        ("dev/console", (5, 1), 0o600),
        ("dev/null", (1, 3), 0o666),
        ("dev/zero", (1, 5), 0o666),
        ("dev/urandom", (1, 9), 0o666),
        ("dev/random", (1, 8), 0o666),
        ("dev/kmsg", (1, 11), 0o600),
    ):
        archive.add(name, stat.S_IFCHR | mode, dev=dev)
    archive.add("proc", stat.S_IFDIR | 0o755)
    archive.add("sys", stat.S_IFDIR | 0o755)
    archive.add("dev/pts", stat.S_IFDIR | 0o755)
    return archive.finish()


def meta_path(work):
    return work / "current.json"


def read_meta(work):
    try:
        return json.loads(meta_path(work).read_text())
    except (FileNotFoundError, json.JSONDecodeError):
        return None


def qemu_is_ours(pid, work):
    try:
        command = Path(f"/proc/{pid}/cmdline").read_bytes().replace(b"\0", b" ")
    except FileNotFoundError:
        return False
    return b"qemu-system-aarch64" in command and os.fsencode(str(work / "guest.cpio")) in command


def stop(work):
    meta = read_meta(work)
    if not meta:
        print("not running")
        return
    pid = int(meta.get("pid", 0))
    if pid > 0 and qemu_is_ours(pid, work):
        os.kill(pid, signal.SIGTERM)
        for _ in range(50):
            if not qemu_is_ours(pid, work):
                break
            time.sleep(0.1)
        if qemu_is_ours(pid, work):
            os.kill(pid, signal.SIGKILL)
            time.sleep(0.2)
    for name in ("qemu.pid", "current.json"):
        path = work / name
        if path.exists():
            path.unlink()
    print("stopped")


def http_request(port, method, path, body=None, headers=None):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=8)
    try:
        connection.request(method, path, body=body, headers=headers or {})
        response = connection.getresponse()
        return response.status, response.getheaders(), response.read()
    finally:
        connection.close()


def login_smoke(port):
    form = "luci_username=root&luci_password="
    headers = {
        "Accept-Language": "zh-CN,zh;q=0.9",
        "Content-Type": "application/x-www-form-urlencoded",
        "Content-Length": str(len(form)),
    }
    status, response_headers, _ = http_request(
        port, "POST", "/cgi-bin/luci/", form, headers
    )
    cookies = [
        value.split(";", 1)[0]
        for name, value in response_headers
        if name.lower() == "set-cookie"
    ]
    if not cookies:
        return status, None, False, "login produced no session cookie"
    status2, _, body = http_request(
        port,
        "GET",
        "/cgi-bin/luci/admin/status/overview",
        headers={"Cookie": "; ".join(cookies), "Accept-Language": "zh-CN,zh;q=0.9"},
    )
    text = body.decode("utf-8", "replace")
    chinese = any("\u4e00" <= char <= "\u9fff" for char in text)
    return status, status2, chinese, "" if status2 == 200 and chinese else "overview or Chinese language failed"


def port_available(port):
    with socket.socket() as probe:
        probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            probe.bind(("127.0.0.1", port))
        except OSError:
            return False
    return True


def tail(path, count=80):
    if not path.exists():
        return "<no console log>"
    lines = path.read_text(errors="replace").splitlines()
    return "\n".join(lines[-count:])


def run(args):
    work = args.work.resolve()
    stop(work)
    if not port_available(args.port):
        raise SystemExit(f"127.0.0.1:{args.port} is already in use")
    fixtures = args.fixtures.resolve()
    overlays = [path.resolve() for path in args.overlay]
    repo = getattr(args, "ip_tiny_repo", None)
    image = build_guest(work, fixtures, overlays, args.log_source, repo)
    index = sha256(repo / "packages.adb") if repo else None
    candidate = work / "guest.cpio.next"
    candidate.write_bytes(image)
    candidate.replace(work / "guest.cpio")
    console = work / "console.log"
    for name in ("console.log", "qemu.pid", "current.json"):
        path = work / name
        if path.exists():
            path.unlink()
    kernel = work / "downloads" / KERNEL_NAME
    verify(kernel, KERNEL_SHA256)
    command = [
        "qemu-system-aarch64",
        "-machine", "virt",
        "-cpu", "cortex-a53",
        "-smp", "2",
        "-m", "256",
        "-accel", "tcg,tb-size=16",
        "-nodefaults",
        "-display", "none",
        "-monitor", "none",
        "-serial", f"file:{console}",
        "-daemonize",
        "-pidfile", str(work / "qemu.pid"),
        "-no-reboot",
        "-kernel", str(kernel),
        "-initrd", str(work / "guest.cpio"),
        "-append", "console=ttyAMA0 rdinit=/init quiet panic=1 luci_homelab=1",
        "-netdev",
        f"user,id=net0,restrict=on,net=10.0.2.0/24,host=10.0.2.2,dhcpstart=10.0.2.15,hostfwd=tcp:127.0.0.1:{args.port}-10.0.2.15:8080",
        "-device", "virtio-net-pci,netdev=net0",
    ]
    completed = subprocess.run(command, text=True, capture_output=True)
    if completed.returncode != 0:
        raise SystemExit(f"QEMU failed: {completed.stderr.strip()}\n{tail(console)}")
    pid = int((work / "qemu.pid").read_text().strip())
    metadata = {
        "pid": pid,
        "port": args.port,
        "log_source": args.log_source,
        "ip_tiny_index": index,
        "overlays": [str(path) for path in overlays],
        "fixtures": str(fixtures),
        "started": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    }
    meta_path(work).write_text(json.dumps(metadata, indent=2) + "\n")

    deadline = time.monotonic() + args.timeout
    last_error = "not started"
    while time.monotonic() < deadline:
        if not qemu_is_ours(pid, work):
            raise SystemExit(f"QEMU exited before readiness\n{tail(console)}")
        try:
            http_request(args.port, "GET", "/cgi-bin/luci/", headers={"Accept-Language": "zh-CN"})
            break
        except OSError as error:
            last_error = str(error)
            time.sleep(0.25)
    else:
        raise SystemExit(f"guest HTTP did not become ready: {last_error}\n{tail(console)}")

    login = None
    # rpcd can lag behind the ready marker when several TCG guests run at once.
    # Keep readiness bounded by --timeout while allowing the login smoke to
    # settle without turning a slow response into a false startup failure.
    smoke_deadline = time.monotonic() + min(60, max(args.timeout, 25))
    while time.monotonic() < smoke_deadline:
        try:
            login = login_smoke(args.port)
            if login[1] == 200 and login[2]:
                break
        except OSError as error:
            last_error = str(error)
        time.sleep(0.25)
    if not login or login[1] != 200 or not login[2]:
        raise SystemExit(f"synthetic login smoke failed: {login}; {last_error}\n{tail(console)}")

    print(f"pid={pid}")
    print(f"url=http://127.0.0.1:{args.port}/cgi-bin/luci/")
    print(f"overlays={','.join(str(path) for path in overlays) or '<public-v0.4.1>'}")
    print(f"login=root + empty password (RAM guest only), zh-CN=yes")
    print(f"smoke=login:{login[0]},overview:{login[1]},chinese:{login[2]}")
    print(f"console={console}")


def status(work):
    meta = read_meta(work)
    if not meta:
        print("not running")
        return
    pid = int(meta["pid"])
    state = "running" if qemu_is_ours(pid, work) else "not running"
    print(f"{state} pid={pid} url=http://127.0.0.1:{meta['port']}/cgi-bin/luci/")
    print(f"overlays={','.join(meta.get('overlays', [])) or '<public-v0.4.1>'}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)

    prep = subparsers.add_parser("prepare", help="download, verify and extract the public inputs")
    prep.add_argument("--work", type=Path, required=True)
    prep.add_argument("--rom-url", help="public v0.4.1 sysupgrade asset URL for first download")
    prep.add_argument("--kernel-url", default=KERNEL_URL)
    prep.add_argument("--unsquashfs", help="native unsquashfs4 executable")
    prep.set_defaults(action=prepare)

    for name in ("run", "restart"):
        start = subparsers.add_parser(name, help="build the RAM guest and start or replace QEMU")
        start.add_argument("--work", type=Path, required=True)
        start.add_argument("--fixtures", type=Path, required=True)
        start.add_argument("--overlay", type=Path, action="append", default=[])
        start.add_argument("--ip-tiny-repo", type=Path, help="install ip-tiny from a signed offline base repository in RAM")
        start.add_argument("--log-source", choices=LOG_FIXTURES, default="none",
                           help="opt in to disposable logd markers or the file fallback")
        start.add_argument("--port", type=int, default=18080)
        start.add_argument("--timeout", type=int, default=120)
        start.set_defaults(action=run)

    for name in ("stop", "status", "logs"):
        command = subparsers.add_parser(name)
        command.add_argument("--work", type=Path, required=True)
        command.set_defaults(action={"stop": lambda a: stop(a.work.resolve()), "status": lambda a: status(a.work.resolve()), "logs": lambda a: print(tail(a.work / "console.log", 120))}[name])

    args = parser.parse_args()
    args.action(args)


if __name__ == "__main__":
    main()
