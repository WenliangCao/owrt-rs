#!/usr/bin/env python3
"""Read-only inventory of an extracted public AX3000T root, not a live router."""
import argparse
from collections import Counter
import json
from pathlib import Path
import re
import subprocess as sp

from build import ENTRIES, STOCK_SHA, TARGET, require, sha


def needed(path):
    report = sp.check_output(["readelf", "-dW", path], text=True, stderr=sp.DEVNULL)
    return set(re.findall(r"\(NEEDED\).*?\[(.*?)\]", report))


def inventory(root):
    helper = root / TARGET
    require(not helper.is_symlink() and sha(helper) == STOCK_SHA, "wrong upstream CGI helper")
    dependencies = {}
    for record in (root / "lib/apk/db/installed").read_text().split("\n\n"):
        fields = {line[0]: line[2:] for line in record.splitlines() if line[:2] in ("P:", "D:")}
        if "P" in fields:
            dependencies[fields["P"]] = fields.get("D", "").split()
    require(len(dependencies) == 165, "wrong public v0.4.1 inventory")
    for entry in ENTRIES:
        require((root / "www/cgi-bin" / ("cgi-" + entry)).readlink() ==
                Path("../../usr/libexec/cgi-io"), "unexpected link")
    applets = ["sh", "ln", "cp", "mv", "rm", "rmdir", "mktemp", "chmod",
               "readlink", "sha256sum", "md5sum"]
    links = []
    for applet in applets:
        path, = [root / folder / applet for folder in ("bin", "usr/bin")
                 if (root / folder / applet).is_symlink()]
        require(path.resolve() == root / "bin/busybox", "unexpected BusyBox provider")
        links.append(str(path.relative_to(root)))
    references = []
    consumers = Counter()
    libraries = needed(helper)
    count = 0
    for path in sorted(root.rglob("*")):
        if path.is_symlink() or not path.is_file():
            continue
        data = path.read_bytes()
        if re.search(rb"cgi-(io|upload|download|exec|backup)", data):
            references.append(str(path.relative_to(root)))
        if data.startswith(b"\x7fELF"):
            count += 1
            if path != helper:
                consumers.update(libraries & needed(path))
    reverse = {name: sorted(p for p, d in dependencies.items() if p != "cgi-io" and name in d)
               for name in ["cgi-io", *dependencies["cgi-io"]]}
    imports = sp.check_output(["readelf", "-sW", "--use-dynamic", helper], text=True)
    return {"busybox_links": links, "package_count": len(dependencies), "elf_magic_count": count,
            "literal_references": references, "other_direct_elf_consumers": dict(consumers),
            "other_exact_declared_consumers": {n: len(v) for n, v in reverse.items()},
            "cgi_package_consumers": reverse["cgi-io"],
            "cgi_dynamic_loader_import": bool(re.search(r"\b(?:dlopen|dlsym)\b", imports))}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--root", type=Path, required=True, help="extracted public v0.4.1 root")
    print(json.dumps(inventory(p.parse_args().root.resolve()), sort_keys=True, indent=2))
