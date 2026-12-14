#!/usr/bin/env python3
"""Read-only, independent check of literal imports and package dependency edges."""
from collections import defaultdict
import json
import os
from pathlib import Path
import re
import subprocess as sp
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/validation"))
from images import reference

DSO = Path("lib/libfstools.so")
MIGRATED = {Path("sbin/factoryreset"), Path("sbin/mount_root")}
DEPS = ["libfstools.so", "libubox.so.20260213", "libgcc_s.so.1", "libc.so"]


def readelf(path, option):
    return sp.check_output(["readelf", "-W" + option, path],
                           stderr=sp.DEVNULL, env={**os.environ, "LC_ALL": "C"})


def scan(root):
    files = reference(root)
    names = {row.split()[-1] for row in readelf(root / DSO, "Ds").splitlines()
             if re.search(rb"\bGLOBAL +DEFAULT +\d+ +\w+", row)} - {b"_init", b"_fini"}
    if len(names) != 33:
        raise ValueError("unexpected libfstools export table")
    dependencies = defaultdict(set)
    imports = defaultdict(set)
    literals = defaultdict(set)
    loaders = []
    for key in sorted(files):
        path = root / key
        if key == DSO or path.is_symlink() or not path.is_file():
            continue
        data = path.read_bytes()
        for symbol in names:
            if b"\0" + symbol + b"\0" in data:
                literals[key].add(symbol.decode())
        if not data.startswith(b"\x7fELF"):
            continue
        for match in re.findall(rb"\(NEEDED\).*?\[(.*?)\]", readelf(path, "d")):
            dependencies[match.decode()].add(key)
        for row in readelf(path, "Ds").splitlines():
            fields = row.split()
            if b"UND" in fields and fields[-1] in names:
                imports[key].add(fields[-1].decode())
        if b"dlopen\0" in data or b"dlsym\0" in data:
            loaders.append(str(key))
    if (set(imports) != MIGRATED or imports != literals
            or dependencies["libfstools.so"] != MIGRATED):
        raise ValueError("unexpected static or literal imports")
    consumers = []
    for stanza in (root / "lib/apk/db/installed").read_text().split("\n\n"):
        meta = dict(row.split(":", 1) for row in stanza.splitlines() if row.startswith(("P:", "D:")))
        if any("fstools" in d for d in meta.get("D", "").split()):
            consumers.append(meta["P"])
    if consumers != ["base-files"]:
        raise ValueError("unexpected APK consumers")
    return {"exports": len(names), "loader_literals": loaders, "apk_consumers": consumers,
            "imports": {str(k): sorted(v) for k, v in imports.items()},
            "other_consumers": {name: len(dependencies[name] - MIGRATED) for name in DEPS}}


if __name__ == "__main__":
    print(json.dumps(scan(Path(os.environ["STOCK_ROOT"])), indent=2, sort_keys=True))
