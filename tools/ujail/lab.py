"""Assemble a tiny newc ramdisk from release files; no host mounts, root or NIC."""
import argparse
import json
import os
from pathlib import Path
import stat

HERE = Path(__file__).parent

class Archive:
    def __init__(self):
        self.data = bytearray()
        self.seen = set()

    def add(self, name, mode, body=b"", dev=(0, 0)):
        if name in self.seen:
            return
        if "/" in name:
            self.add(name.rsplit("/", 1)[0], stat.S_IFDIR | 0o755)
        self.seen.add(name)
        raw = os.fsencode(name) + b"\0"
        self.data.extend(b"070701")
        for field in [len(self.seen), mode, 0, 0, 1, 0, len(body), 0, 0, *dev, len(raw), 0]:
            self.data.extend(f"{field:08x}".encode())
        for part in (raw, body):
            self.data.extend(part)
            self.data.extend(b"\0" * (-len(self.data) % 4))

    def tool(self, name, path):
        # A symlink to a valid *host* executable may be a broken guest link.
        # Only reproduce symlinks for the pinned firmware tree, never probes.
        if (path.is_symlink() or not path.is_file() or not (path.stat().st_mode & 0o111)
                or path.read_bytes()[:4] != b"\x7fELF"):
            raise ValueError(f"expected regular test ELF: {path}")
        self.put(name, path)

    def put(self, name, path):
        if path.is_symlink():
            self.add(name, stat.S_IFLNK | 0o777, os.fsencode(os.readlink(path)))
        else:
            self.add(name, stat.S_IFREG | 0o755, path.read_bytes())

def add_bundles(out):
    def config(mode):
        return {
            "ociVersion": "1.0.2",
            "root": {"path": "/bundle", "readonly": True},
            "hostname": "oci-host",
            "process": {
                "args": ["/bin/probe", mode], "cwd": "/",
                "env": ["FROM_BUNDLE=1"],
                "user": {"uid": 0, "gid": 0},
                "noNewPrivileges": True,
                "rlimits": [{"type": "RLIMIT_NOFILE", "soft": 32, "hard": 64}],
                "capabilities": {k: [] for k in [
                    "effective", "bounding", "inheritable", "permitted", "ambient"
                ]},
            },
            "mounts": [{"destination": "/sample", "source": "/tmp/item",
                        "type": "bind", "options": ["bind", "ro", "noexec", "nosuid"]}],
            "linux": {
                "namespaces": [{"type": key} for key in ["mount", "pid", "uts", "ipc"]],
                "maskedPaths": ["/hidden"], "readonlyPaths": ["/public"],
                "devices": [{"path": "/dev/lab-null", "type": "c", "major": 1,
                             "minor": 3, "fileMode": 438}],
                "rootfsPropagation": "rprivate",
            },
            "annotations": {"org.test": "annotated"},
        }

    def put(name, data):
        out.add(f"etc/bundles/{name}/config.json", stat.S_IFREG | 0o644,
                json.dumps(data, separators=(",", ":")).encode())

    put("base", config("oci"))
    relative = config("oci")
    relative["root"]["path"] = "rootfs"
    put("relative", relative)
    incomplete = config("marker")
    incomplete["mounts"][0]["destination"] = "/missing-slot"
    put("incomplete", incomplete)
    live = config("ready")
    live["process"]["oomScoreAdj"] = 40
    live["linux"]["resources"] = {
        "pids": {"limit": 4}, "memory": {"limit": 16777216},
        "cpu": {"shares": 1024}, "unified": {"memory.high": "12582912"},
    }
    put("live", live)
    blocked = config("blocked-device")
    blocked["linux"]["resources"] = {"devices": [
        {"allow": True, "type": "a", "access": "rwm"},
        {"allow": False, "type": "c", "major": 1, "minor": 5, "access": "r"},
    ]}
    put("devices", blocked)
    restricted = config("restrictions")
    restricted["linux"]["resources"] = {"pids": {"limit": 1}}
    restricted["linux"]["sysctl"] = {"kernel.domainname": "guest-scope"}
    restricted["linux"]["seccomp"] = {
        "defaultAction": "SCMP_ACT_ALLOW", "architectures": ["SCMP_ARCH_AARCH64"],
        "syscalls": [{"names": ["getpriority"], "action": "SCMP_ACT_ERRNO", "errnoRet": 1}],
    }
    put("restricted", restricted)
    for name in ("hook", "hookfail", "timeout", "interrupt", "noexec"):
        row = config("oci" if name == "hook" else "marker")
        row["hooks"] = {
            k: [{"path": "/bin/sh", "args": ["/bin/sh", "-c", f"echo HOOK-{k}"]}]
            for k in ("createRuntime", "createContainer", "startContainer", "poststart", "poststop")
        }
        if name == "hookfail":
            row["hooks"]["startContainer"] = [{"path": "/bin/false"}]
        if name in ("timeout", "interrupt"):
            row["hooks"]["createRuntime"] = [{
                "path": "/bin/sleep", "args": ["sleep", "6"], "timeout": 1 if name == "timeout" else 4,
            }]
        if name == "noexec":
            row["process"]["args"] = ["/nonexistent"]
        put(name, row)
    busy = config("marker")
    busy["linux"]["cgroupsPath"] = "/reserved"
    put("busy", busy)
    invalid = config("marker")
    invalid["linux"]["resources"] = {"unified": {"memory.missing": "1"}}
    put("invalid", invalid)
    unrelated = config("marker")
    unrelated["linux"]["sysctl"] = {"kernel.unrelated": "0"}
    put("unrelated", unrelated)
    missing = config("marker")
    missing["mounts"][0]["source"] = "/missing"
    put("missing", missing)



def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("release", type=Path)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--native", type=Path)
    parser.add_argument("--only", type=Path,
                        help="native-only APK payload, without C or selection helpers")
    parser.add_argument("--tools", type=Path, required=True)
    parser.add_argument("--bench", action="store_true")
    parser.add_argument("--stage", type=Path)
    parser.add_argument("--unit", action="store_true")
    parser.add_argument("--peer", type=Path)
    parser.add_argument("--counts", type=Path)
    args = parser.parse_args()
    root = args.release
    if args.only and (args.native or args.bench or args.stage or args.counts or args.peer or args.unit):
        parser.error("--only cannot be combined with other modes")
    out = Archive()
    if args.only:
        out.add("etc/ujail-only", stat.S_IFREG | 0o400, b"NATIVE")
        out.tool("sbin/ujail", args.only / "sbin/ujail")
    else:
        out.put("sbin/ujail", root / "sbin/ujail")
    out.add("dev/console", stat.S_IFCHR | 0o600, dev=(5, 1))
    out.add("dev/null", stat.S_IFCHR | 0o666, dev=(1, 3))
    out.add("newroot", stat.S_IFDIR | 0o755)
    for pattern in ["lib/*.so*", "usr/lib/*.so*", "etc/capabilities/*.json",
                    "usr/sbin/wpad", "usr/sbin/hostapd", "usr/sbin/wpa_supplicant",
                    "usr/sbin/dnsmasq", "usr/sbin/ntpd", "usr/sbin/ntpd-hotplug",
                    "usr/share/libubox/jshn.sh", "usr/bin/jshn", "usr/bin/env",
                    "usr/share/dnsmasq/*", "usr/lib/dnsmasq/dhcp-script.sh",
                    "etc/passwd", "etc/group",  "bin/ubus", "bin/busybox",
                    "sbin/ubusd", "sbin/procd", "sbin/logd"]:
        for path in sorted(root.glob(pattern)):
            out.put(str(path.relative_to(root)), path)
    for directory in ["bin", "sbin", "usr/bin", "usr/sbin"]:
        for path in (root / directory).iterdir():
            if path.is_symlink() and Path(os.readlink(path)).name == "busybox":
                out.put(str(path.relative_to(root)), path)
    out.add("etc/ujail-guest", stat.S_IFREG | 0o400, b"DISPOSABLE\n")
    for name in ["probe", "static-probe"] + (["bench"] if args.bench else []):
        out.tool("bin/" + name, args.tools / name)
    if args.counts:
        for name in ("count-c", "count-r"):
            out.tool(f"bin/{name}", args.counts / name)
    if args.peer:
        out.tool("bin/test-peer", args.peer)
    if args.unit:
        for lib in ["platform", "ubus", "ujail"]:
            out.tool(f"bin/test-{lib}", args.tools / "unit" / lib)
    if args.stage:
        for item in ["usr/sbin/owrt-select-ujail", "usr/libexec/owrt-ujail/native",
                     "usr/libexec/owrt-ujail/stock"]:
            stage = args.stage / item
            if stage.is_symlink() or stage.stat().st_mode & 0o7777 != 0o755:
                raise ValueError(f"invalid staged {item}")
            out.put(item, stage)
    add_bundles(out)
    out.put("init", HERE / "guest-init.in")
    out.put("bin/run", HERE / "guest-run.in")
    if args.native:
        out.tool("sbin/ujail-rs", args.native)
    out.add("TRAILER!!!", 0)
    args.archive.write_bytes(out.data)

if __name__ == "__main__":
    main()
