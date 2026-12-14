#!/usr/bin/env python3
"""Regenerate the source-to-contract map and the pinned image caller census.

Run against the source extracted by control.py and the public v0.4.1 release
tree only. Inspection tags are manually assigned. No automatic coverage claim.
"""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess as sp
import tomllib

from control import SOURCES
from fixture import require

ROOT = Path(__file__).resolve().parents[2]
# Definition order, fixed by the verified source archive. A tag names a
# contract group in COVERAGE.md, not a fictional per-function line trace.
GROUPS = {
    "progress.c": "P P P P P",
    "progress.h": "P",
    "uclient-backend.h": "E",
    "uclient-fetch.c": "P X F R B N F Q E E L L O T L L O O",
    "uclient-http.c": (
        "N E E E E R E E Q A R Q X "
        "A A A A A A A A A Q R R R "
        "B B B B E N T T T T T T T "
        "N E E T E Q Q Q Q Q B D T N V"
    ),
    "uclient-utils.c": "A U A A A A A F",
    "uclient-utils.h": "A",
    "uclient.c": "N U U D U E E E X U E N E Q Q T B V E E E E E E L",
    "uclient.h": "D",
    "ucode.c": "M M M M M M V M M M M M V M M M M M M V M M V M M",
}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def source_map(archive, directory):
    name = next(k for k in SOURCES if k.startswith("uclient-"))
    require(sha((archive / name).read_bytes()) == SOURCES[name], "wrong source archive")
    path = directory / name.removesuffix(".tar.zst")
    files = sorted([*path.glob("*.h"), *path.glob("*.c")])
    require(set(p.name for p in files) == set(GROUPS), "C file inventory changed")
    out = ["file\tstart\tend\tfunction\tcontract"]
    hashes = {}
    functions = 0
    for p in files:
        data = p.read_bytes()
        src = data.decode()
        member = sp.check_output(
            ["tar", "--zstd", "-xOf", archive / name, p.parent.name + "/" + p.name]
        )
        require(member == data, "extracted source drift")
        hashes[p.name] = dict(sha256=sha(data), lines=len(src.splitlines()))
        tags = GROUPS[p.name].split()
        # This specific tree uses a column-zero brace for every definition.
        # Check both that convention and the fixed manual tag denominator.
        functions_here = list(
            re.finditer(r"^([a-zA-Z_\s*]*?)(\w+)\(([^;{}]*?)\)\s*\n\{", src, re.M)
        )
        require(len(tags) == src.count("\n{\n") == len(functions_here), p.name)
        for tag, item in zip(tags, functions_here, strict=True):
            start = src.count("\n", 0, item.start(2)) + 1
            end = src.count("\n", 0, src.index("\n}", item.end())) + 2
            out.append(f"{p.name}\t{start}\t{end}\t{item[2]}\t{tag}")
            functions += 1
    require(functions == 139, "function count")
    return hashes, "\n".join(out) + "\n"


def census(root):
    require(
        sha((root / "bin/uclient-fetch").read_bytes())
        == "899a27bc08f58cb302ddba34ab09d0e66143cb85f3f3938681cf42379657f13c",
        "wrong release",
    )
    db = root / "lib/apk/db/installed"
    packages = {}
    for entry in db.read_text().split("\n\n"):
        # Keep package-level fields, not per-file data.
        info = {
            x[0]: x[2:]
            for x in entry.split("\nF:", 1)[0].splitlines()
            if len(x) >= 2 and x[1] == ":"
        }
        if "P" in info:
            packages[info["P"]] = {k: info.get(k, "") for k in "VDp"}
    relevant = {
        k: v
        for k, v in packages.items()
        if re.search(r"wget|uclient|ustream", k + " " + v["D"] + " " + v["p"])
    }
    elfs = {}
    hits = {}
    helpers = {
        "base64_encode",
        "bin_to_hex",
        "http_digest_calculate_auth_hash",
        "http_digest_calculate_response",
    }
    exports, candidates = {}, {}
    count = 0
    symlinks = {}
    for path in sorted(root.rglob("*")):
        name = "/" + str(path.relative_to(root))
        if path.is_symlink():
            count += 1
            target = str(path.readlink())
            if re.search(r"wget|uclient", name + " " + target, re.I):
                symlinks[name] = target
            continue
        if not path.is_file():
            continue
        count += 1
        data = path.read_bytes()
        if data.startswith(b"\x7fELF"):
            dynamic = sp.check_output(["readelf", "-dW", path], text=True)
            elfs[name] = re.findall(r"\(NEEDED\).*?\[(.*?)\]", dynamic)
            if any(symbol.encode() in data for symbol in helpers):
                symbols = sp.check_output(["readelf", "-Ws", "--use-dynamic", path], text=True)
                for line in symbols.splitlines():
                    row = line.split()
                    if len(row) >= 8 and row[4] in ("GLOBAL", "WEAK") and row[7] in helpers:
                        table = candidates if row[6] == "UND" else exports
                        table.setdefault(name, []).append(row[7])
            if re.search(rb"uclient|\bwget\b", data, re.I):
                hits[name] = "ELF literal"
        elif not name.startswith("/lib/apk/"):
            lines = [
                i
                for i, line in enumerate(data.splitlines(), 1)
                if re.search(rb"uclient|\bwget\b", line, re.I)
            ]
            if lines:
                hits[name] = lines
    require((len(packages), count, len(elfs)) == (165, 1151, 173), "wrong release census")
    direct = sorted(name for name, needed in elfs.items() if "libuclient.so" in needed)
    require(direct == ["/bin/uclient-fetch", "/usr/lib/ucode/uclient.so"], "consumer set changed")
    audit = {}
    for name in [*direct, "/usr/lib/libuclient.so", "/lib/libustream-ssl.so", "/usr/bin/apk"]:
        p = root / name.lstrip("/")
        # Release ELFs need not have section headers.
        symbols = sp.check_output(["readelf", "-Ws", "--use-dynamic", p], text=True)
        client = sorted(
            row.split()[-1]
            for row in symbols.splitlines()
            if row.split() and row.split()[-1].startswith("uclient_")
        )
        audit[name] = dict(
            bytes=p.stat().st_size, sha256=sha(p.read_bytes()), needed=elfs[name], api=client
        )
    require(len(audit["/usr/lib/libuclient.so"]["api"]) == 23, "ABI drift")
    require(set(exports["/usr/lib/libuclient.so"]) == helpers, "helper symbol drift")
    return dict(
        unprefixed_exports=exports,
        unprefixed_imports_not_necessarily_from_uclient=candidates,
        package_count=len(packages),
        paths=count,
        ELFs=len(elfs),
        packages=relevant,
        literal_hits_outside_apk_metadata=hits,
        symlinks=symlinks,
        direct=direct,
        details=audit,
    )


def dependencies():
    def packages(component):
        path = ROOT / "components" / component / "Cargo.lock"
        return {
            p["name"] + "@" + p["version"]
            for p in tomllib.loads(path.read_text())["package"]
            if "source" in p
        }

    base = packages("httpd")
    app = packages("uclient")
    suite = packages("uclient/shared")
    return dict(
        httpd=sorted(base),
        client_extra=sorted(app - base),
        suite_extra=sorted(suite - base),
        client_missing=sorted(base - app),
        suite_missing=sorted(base - suite),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ["source", "control", "root", "out"]:
        parser.add_argument("--" + key, type=Path, required=True)
    a = parser.parse_args()
    hashes, ledger = source_map(a.source, a.control)
    result = dict(source=hashes, image=census(a.root), registry_locks=dependencies())
    a.out.mkdir(parents=True, exist_ok=True)
    (a.out / "functions.tsv").write_text(ledger)
    (a.out / "inventory.json").write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")


if __name__ == "__main__":
    main()
