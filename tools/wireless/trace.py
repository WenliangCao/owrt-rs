#!/usr/bin/env python3
"""Replay pinned release again with named-function entries instrumented.

Trace only a disposable copy. It must still match *all* uninterpreted fixture
bytes generated in the same environment, including count, order and files.
"""
import argparse
from collections import Counter
import csv
import json
from pathlib import Path
import re
import shutil
import tempfile

import check

FUNCTION = re.compile(
    r"(?m)^[ \t]*(?:(?:export\s+)?function\s+([a-zA-Z0-9_]+)|"
    r"([a-zA-Z0-9_]+):\s*function)\([^)]*\)\s*\{")
SHELL = re.compile(r"(?m)^([a-zA-Z0-9_]+)\(\)\s*\{")
LOCATIONS = {
    "lib/netifd/wireless/mac80211.sh": "runtime,model,phy",
    "lib/wifi/mac80211.uc": "detect",
    "sbin/wifi": "cli",
    "usr/share/hostap/common.uc": "phy,wdev (shared with wpad; retain file)",
    "usr/share/hostap/wdev.uc": "wdev,phy",
    "usr/share/hostap/wifi-detect.uc": "detect,phy",
    **{f"usr/share/ucode/wifi/{file}.uc": native for file, native in
       {"common": "model,radio,ap,sta", "netifd": "mod,runtime",
        "validate": "schema", "utils": "phy", "hostapd": "radio",
        "iface": "auth,model", "ap": "ap", "supplicant": "sta"}.items()},
}

# Capture only inserted lines. Never discard normal errors or return codes.
WRAPPER = r'''#!/usr/bin/env python3
from pathlib import Path
import re
import subprocess
import sys
import json
here = Path(__file__).parent
exe = json.loads((here/"real").read_text())
r = subprocess.run([exe, *sys.argv[1:]], capture_output=True)
entries = re.compile(rb"OWRT_WIRELESS_([0-9]+)\n")
with (here/"trace").open("ab") as f:
    for found in entries.findall(r.stderr):
        f.write(found+b"\n")
sys.stdout.buffer.write(r.stdout)
sys.stderr.buffer.write(entries.sub(b"", r.stderr))
sys.exit(r.returncode)
'''


def verify(release, qemu, expected, report):
    labels = []
    with tempfile.TemporaryDirectory(prefix="wifi-observe-") as directory:
        work = Path(directory).resolve()
        source = work/"source"
        raw = work/"cases"
        raw.mkdir()
        (work/"real").write_text(json.dumps(shutil.which(qemu) or str(Path(qemu).resolve())))
        observe = work/"observe"
        observe.write_text(WRAPPER)
        observe.chmod(0o700)

        def copy(root):
            shutil.copytree(root, source, symlinks=True)
            for name in sorted(LOCATIONS):
                script = source/name
                assert script.resolve().is_relative_to(source) and not script.is_symlink()
                text = script.read_text()
                shell = name == "sbin/wifi"
                def enter(match):
                    i = len(labels)
                    line = text.count("\n", 0, match.start())+1
                    labels.append((name, line, next(g for g in match.groups() if g)))
                    marker = f"OWRT_WIRELESS_{i}"
                    entry = f' echo "{marker}" >&2;' if shell else f' warn("{marker}\\n");'
                    return match[0]+entry
                script.write_text((SHELL if shell else FUNCTION).sub(enter, text))
            return source

        check.generate(release.resolve(), str(observe), raw, None, instrument=copy)
        names = {p.name for p in raw.iterdir()}
        assert names == {p.name for p in expected.glob("*.json")}
        for name in sorted(names):
            assert (raw/name).read_bytes() == (expected/name).read_bytes(), name
        counts = Counter(map(int, (work/"trace").read_text().splitlines()))
        assert all(0 <= i < len(labels) for i in counts)
        with report.open("x") as stream:
            out = csv.writer(stream, lineterminator="\n")
            out.writerow(["path", "line", "function", "trace_entries", "rust_area"])
            for i, (name, line, function) in enumerate(labels):
                out.writerow([name, line, function, counts[i], LOCATIONS[name]])
        print(f"{len(counts)} / {len(labels)} named entries, {sum(counts.values())} calls, {len(names)} outputs unchanged")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("release", type=Path)
    p.add_argument("cases", type=Path)
    p.add_argument("--qemu", default="qemu-aarch64")
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    verify(args.release, args.qemu, args.cases, args.out)
