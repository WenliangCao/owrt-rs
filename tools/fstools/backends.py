#!/usr/bin/env python3
"""Secondary backends: only newly created, disconnected guest disks."""
import json
from pathlib import Path
import sys
import tempfile

import guest

SUITES = {
    "mtd": ["mtd-blank", "mtd-first", "mtd-warm"],
    "tail": ["tail-first", "tail-driver", "tail-warm", "tail-reset"],
    "gpt": ["gpt-blank", "gpt-first", "gpt-warm", "gpt-reset"],
    "empty": ["no-overlay-first"],
    "space": ["space"],
    "upgrade": ["nand", "rescue"],
}


def run(candidate, suites):
    results = {}
    for suite in suites:
        with tempfile.TemporaryDirectory() as d:
            work = Path(d)
            extras = {}
            if suite == "upgrade":
                extras["lib/libfstools.so"] = guest.STOCK / "lib/libfstools.so"
                for name in ("factoryreset", "mount_root"):
                    extras["usr/libexec/owrt-stock/sbin/" + name] = guest.STOCK / "sbin" / name
            rom = guest.make_root(work, candidate, extras)
            (work / "ramdisk").write_bytes(guest.initramfs(rom, generic=suite == "tail", gpt=suite == "gpt"))
            for phase in SUITES[suite]:
                results[phase] = guest.boot(work, phase, "rust")
    return {"candidate": guest.digest(candidate), "checks": results}


if __name__ == "__main__":
    print(json.dumps(run(Path(sys.argv[1]), sys.argv[2:] or SUITES), sort_keys=True))
