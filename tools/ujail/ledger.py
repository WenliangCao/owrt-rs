#!/usr/bin/env python3
"""Regenerate the reviewed *source* denominator. This is not branch coverage."""
import argparse
import hashlib
from pathlib import Path
import re
import subprocess as sp
import tempfile

from count import PINS

# Pinned file and function names. For jail.c label by the start of each
# reviewed semantic block; the source hash below makes ranges unambiguous.
JAIL = {
    172: "NS", 187: "OWNER", 288: "ROOT", 351: "PTY", 437: "HOOK",
    523: "SYSCTL", 594: "DEV", 682: "ROOT", 780: "OWNER", 794: "ROOT",
    836: "MAP", 901: "CREDS", 950: "LIMIT", 967: "ENV", 1009: "CLI",
    1050: "NS", 1102: "LIFE", 1170: "GATE", 1338: "NS", 1347: "ENV",
    1385: "ROOT", 1441: "HOOK", 1597: "CREDS", 1682: "LIMIT", 1751: "OCI",
    1814: "NS", 1953: "MAP", 2049: "DEV", 2134: "SYSCTL", 2207: "OCI",
    2401: "LIMIT", 2434: "BUS", 2526: "PID", 2549: "ROOT", 2592: "CLI",
    2943: "GATE", 3168: "HOOK", 3182: "LIFE",
}
DEFAULTS = {
    "capabilities.c": "CAP", "cgroups-bpf.c": "DEVFILTER", "cgroups.c": "CG",
    "elf.c": "ELF", "fs.c": "MOUNT", "fs.h": "ELF", "netifd.c": "NET",
    "preload.c": "PRELOAD", "seccomp.c": "PRELOAD", "seccomp-oci.h": "OFF",
    "seccomp-oci.c": "FILTER", "seccomp-syscalls-helpers.h": "FILTER",
}


def category(name, line):
    if name == "jail.c":
        return JAIL[max(n for n in JAIL if n <= line)]
    if name == "fs.c" and line >= 464:
        return "ELF"
    if name == "cgroups.c" and 296 <= line < 602:
        return "IO"
    if name == "netifd.c" and line == 64:
        return "UCI"
    if name == "elf.c" and (line < 105 or line >= 264):
        return "SEARCH"
    return DEFAULTS[name]


def functions(source):
    def scrub(match):
        return re.sub(r"[^\n]", " ", match[0])

    # Keep offsets and newlines; ignore macro definitions, comments and literals.
    clean = re.sub(r'//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'',
                   scrub, source, flags=re.S)
    clean = re.sub(r"^[ \t]*\#(?:\\\n|[^\\\n]|\\.)*", scrub, clean, flags=re.M)
    signature = re.compile(r'^([a-zA-Z_][\w \t*\n]*?)\s*\(([^;{}]*)\)\s*\{', re.M)
    last = 0
    for match in signature.finditer(clean):
        token = re.findall(r"\w+", match[1])[-1]
        if token in {"if", "while", "for", "switch", "return", "sizeof"}:
            continue
        begin = clean.count("\n", 0, match.start()) + 1
        # The pinned project closes every definition with a column-zero brace.
        end = clean.count("\n", 0, clean.index("\n}", match.end())) + 2
        if begin <= last:
            raise ValueError(f"overlapping range: {token}")
        yield begin, end, token
        last = end


def render(folder):
    name = next(key for key in PINS if key.startswith("procd-"))
    archive = folder / f"{name}.tar.zst"
    if hashlib.sha256(archive.read_bytes()).hexdigest() != PINS[name]:
        raise ValueError("unexpected upstream archive")
    rows = ["file\tlines\tdefinition\tcontract"]
    with tempfile.TemporaryDirectory() as work:
        sp.run(["tar", "--zstd", "-xf", archive, "-C", work, name + "/jail"], check=True)
        files = sorted((Path(work) / name / "jail").iterdir())
        for path in files:
            text = path.read_text()
            for begin, end, token in functions(text):
                rows.append(f"{path.name}\t{begin}-{end}\t{token}\t{category(path.name, begin)}")
    if len(files) != 22 or len(rows) != 147:
        raise ValueError(f"unreviewed denominator: {len(files)} files, {len(rows)-1} definitions")
    return "\n".join(rows) + "\n"


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("sources", type=Path)
    print(render(p.parse_args().sources), end="")
