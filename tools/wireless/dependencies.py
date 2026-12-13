#!/usr/bin/env python3
"""Cross-check the #23 inventory with the release and the SDK package solver."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from check import REPO, check_pins


INVENTORY = REPO/"docs/reviews/rewrite-discovery/data"
PACKAGES = ["wifi-scripts", "ucode-mod-digest", "iw", "libiwinfo20230701",
            "rpcd-mod-iwinfo", "ucode-mod-nl80211", "ucode-mod-rtnl", "ucode"]
REFERENCES = {
    "wifi": r"(?:/sbin/wifi\b|\bwifi\s+(?:up|down|reload|config|isup|status|reconf)\b)",
    "iw": r"(?<![\w-])iw +(?:dev|phy|reg|list)\b",
    "iwinfo": r"(?<!\w)iwinfo(?:[ .'\"]|$)",
    "hostap shared": r"(?:/hostap/common\.uc|from ['\"](?:\./)?common['\"])",
    "wdev": r"wdev\.uc",
    "wifi-scripts": r"wifi\.(?:ap|common|hostapd|iface|netifd|supplicant|utils|validate)\b",
    "digest": r"""(?:from\s+|require\s*\(\s*)['"]digest['"]""",
    "cli fallback": r"(?:lib/(?:wifi|netifd/wireless)|/hostap/wifi-detect\.uc)",
}


def table(name):
    with (INVENTORY/name).open() as f:
        return list(csv.DictReader(f))


def solver(release, apk, folder):
    assert hashlib.sha256(apk.with_name(".apk.bin").read_bytes()).hexdigest() == \
        "333ac1a66c2d616bedbb3bdf8d1d80fdf4e19f8512e0f4241bf8e865dd710930"
    pkgs = table("packages.csv")
    lookup = {p["package"]: p for p in pkgs}
    with tempfile.TemporaryDirectory(prefix="wifi-database-") as directory, \
            (folder/"packages.csv").open("x") as stream:
        out = csv.writer(stream, lineterminator="\n")
        out.writerow(["name", "version", "payload_B", "direct_reverse", "apk_removal_simulation"])
        for tree in ["etc/apk", "lib/apk"]:
            shutil.copytree(release/tree, Path(directory)/tree, symlinks=True)

        def run(*argv):
            return subprocess.run([apk, "--root", directory, "--no-network", *argv],
                                  capture_output=True, text=True, timeout=30, check=True).stdout
        installed = json.loads(run("query", "--from", "installed", "--format", "json",
                                   "--fields", "name,version,depends", "*"))
        by_name = {p["name"]: p for p in installed}
        assert len(by_name) == 165
        for name in PACKAGES:
            pkg = lookup[name]
            assert by_name[name]["version"] == pkg["version"]
            direct = [p["package"] for p in pkgs if name in p["available_providers"].split()]
            simulated = run("del", "--simulate", "--no-scripts", name)
            assert "OK:" in simulated and "not removed due to" in simulated
            lines = " ".join(simulated.split()).split(" OK:", 1)[0]
            print(name, lines, flush=True)
            out.writerow([name, pkg["version"], pkg["bytes"], " ".join(direct), lines])


def references(release, folder):
    items = [i for i in table("image.csv") if i["kind"] != "removed"]
    assert len(items) == 1151
    refs = {k: re.compile(v) for k, v in REFERENCES.items()}
    with (folder/"callers.csv").open("x") as stream:
        out = csv.writer(stream, lineterminator="\n")
        out.writerow(["path", "owner", "kind", "line", "edge"])
        for item in items:
            key, owner, kind = (item[k] for k in ("path", "owner", "kind"))
            path = release/key
            if kind == "link":
                assert path.is_symlink() and str(path.readlink()) == item["immediate_edges"], key
                continue
            assert path.resolve().is_relative_to(release)
            data = path.read_bytes()
            assert hashlib.sha256(data).hexdigest() == item["sha256"], key
            if kind in ("elf", "dso"):
                for library in item["immediate_edges"].split():
                    if library.startswith(("libiwinfo.", "libucode.", "libnl-tiny.")):
                        out.writerow([key, owner, kind, "-", "NEEDED "+library])
            elif kind in ("shell", "ucode") or key.startswith(
                    ("etc/init.d/", "usr/share/rpcd/", "www/luci-static/")):
                for n, line in enumerate(data.decode("utf-8", "replace").splitlines(), 1):
                    for label, regexp in refs.items():
                        if regexp.search(line):
                            out.writerow([key, owner, kind, n, label])
        print(len(items), "pinned regular files and links; scan reports lexical edges only")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("release", type=Path)
    p.add_argument("--apk", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    args.out.mkdir()
    root = args.release.resolve()
    check_pins(root)
    solver(root, args.apk.resolve(), args.out)
    references(root, args.out)
