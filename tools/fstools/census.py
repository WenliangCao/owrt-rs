#!/usr/bin/env python3
"""Source/caller census. The denominator is NOT executed-line coverage."""
from collections import Counter
import hashlib
import os
from pathlib import Path
import re
import subprocess as sp
import tempfile

from build import SOURCES


def owner(path, name):
    if path == "mount_root.c":
        return "entry"
    if path == "factoryreset.c":
        return "reset"
    if path == "block.c":
        return "extroot" if name in ("main_extroot", "mount_extroot", "check_extroot") else "block"
    if path == "blockd.c":
        return "blockd"
    if path in ("probe.c", "probe-libblkid.c", "ubi.c"):
        return "probes"
    if "snapshot" in path:
        return "snapshot"
    if path in ("libfstools/mount.c", "libfstools/find.c"):
        return "mount"
    if path == "libfstools/extroot.c":
        return "extroot"
    if path == "libfstools/overlay.c":
        if name in ("handle_rmdir", "foreachdir", "overlay_delete"):
            return "reset"
        if name in ("ovl_move_mount", "foreach_mount", "handle_whiteout", "switch2jffs",
                    "jffs2_switch"):
            return "deferred"
        return "overlay"
    if path == "libfstools/ubi.c":
        return "ubi"
    if path == "libfstools/common.c":
        return "format" if name in ("use_f2fs", "block_volume_format") else "probe"
    if path == "libfstools/rootdisk.c":
        return "tail"
    if path in ("libfstools/partname.c", "libfstools/fit.c"):
        return "block-media"
    if "erase" in name or name.endswith("_write"):
        return "raw"
    if path == "libfstools/mtd.c":
        return "mtd"
    if path in ("libfstools/volume.h", "libfstools/volume.c"):
        return "driver"
    raise ValueError(f"unassigned: {path}:{name}")


def functions(text):
    # This pinned tree uses column-zero opening braces for functions,
    # except rootdevname. Declarations/macros are not counted. Keep distinct
    # bodies in conditional source even when their names are the same.
    lines = text.splitlines()
    for i, line in enumerate(lines):
        if line.startswith("static char *rootdevname("):
            yield i + 1, "rootdevname"
            continue
        if line != "{":
            continue
        j = i - 1
        while j > 0 and "(" not in lines[j]:
            j -= 1
        m = re.search(r"\b([A-Za-z_][A-Za-z0-9_]*)\s*\(", lines[j])
        if not m or i - j > 6:
            raise ValueError(f"unexpected function boundary: {i}")
        yield j + 1, m[1]


def census(root):
    print("path\tline\tfunction\tgroup")
    tally = Counter()
    for path in sorted([*root.glob("*.c"), *(root / "libfstools").glob("*.[ch]")]):
        relative = path.relative_to(root).as_posix()
        for line, name in functions(path.read_text()):
            group = owner(relative, name)
            tally[group] += 1
            print(relative, line, name, group, sep="\t")
    if len(tally) != 18 or sum(tally.values()) != 190:
        raise ValueError(f"unexpected coverage denominator: {tally}")


if __name__ == "__main__":
    filename, expected = next((name, sha) for name, sha in SOURCES.items()
                              if name.startswith("fstools-"))
    archive = Path(os.environ["VERSIONS"]) / filename
    if hashlib.sha256(archive.read_bytes()).hexdigest() != expected:
        raise ValueError("unrecognized upstream")
    with tempfile.TemporaryDirectory() as d:
        sp.run(["tar", "--zstd", "-xf", archive, "--strip-components=1", "-C", d], check=True)
        census(Path(d))
