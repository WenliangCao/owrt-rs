"""Freeze the two supported native syscall dictionaries from the build headers."""
from pathlib import Path
import re
import subprocess
import sys

def render(compiler):
    text = subprocess.check_output(
        [compiler, "-E", "-dM", "-"], input="#include <sys/syscall.h>\n", text=True)
    names = re.findall(r"^#define __NR_(\w+) ([0-9]+)$", text, re.M)
    return "".join(f"{n} {v}\n" for n, v in sorted(names) if n != "syscalls")

if __name__ == "__main__":
    for arch, cc in zip(["aarch64", "x86_64"], sys.argv[1:], strict=True):
        target = Path(__file__).parents[2] / "components/ujail/src" / f"syscalls-{arch}.txt"
        expected = render(cc)
        if target.is_file() and target.read_text() != expected:
            sys.exit(f"Review header drift before replacing {target}")
        target.write_text(expected)
