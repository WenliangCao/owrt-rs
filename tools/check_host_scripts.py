#!/usr/bin/env python3
"""Recursively parse repository shell sources without executing their bodies."""

import os
from pathlib import Path
import shlex
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]


def shell_for(path):
    with path.open("rb") as source:
        first = source.readline(4096).decode("utf-8", errors="replace").strip()
    words = shlex.split(first[2:]) if first.startswith("#!") else []
    if words and Path(words[0]).name == "env":
        words = words[1:]
        if words and words[0] == "-S":
            words = words[1:]
    interpreter = Path(words[0]).name if words else ""
    if interpreter in ("sh", "dash", "ash", "bash"):
        return "bash" if interpreter == "bash" else "sh"
    if path.suffix == ".sh":
        if words:
            raise ValueError(f"{path}: unsupported shell shebang: {first}")
        return "sh"
    return None


def check(root):
    count = 0
    failed = False
    # No startup hooks inherited from the caller (BASH_ENV, ENV, exported
    # functions). -n parses the file; rc.common and other shebang args never run.
    env = {"PATH": os.defpath, "LC_ALL": "C"}
    for directory in (root / "tools", root / "packaging"):
        if not directory.is_dir():
            raise ValueError(f"missing source directory: {directory}")
        for base, dirs, files in os.walk(directory):
            dirs[:] = sorted(d for d in dirs if d not in (".git", "target", "__pycache__"))
            for name in sorted(files):
                path = Path(base) / name
                if path.is_symlink() or not path.is_file():
                    continue
                shell = shell_for(path)
                if shell is None:
                    continue
                count += 1
                result = subprocess.run([shell, "-n", str(path)], env=env,
                                        stdin=subprocess.DEVNULL, timeout=10)
                if result.returncode:
                    print(f"shell syntax failed: {path.relative_to(root)} ({shell})", file=sys.stderr)
                    failed = True
    print(f"tools: shell syntax {'FAILED' if failed else 'ok'} ({count} files)")
    return int(failed)


def main():
    if len(sys.argv) > 2:
        print("usage: python3 tools/check_host_scripts.py [REPOSITORY_ROOT]", file=sys.stderr)
        return 2
    root = Path(sys.argv[1]).resolve() if len(sys.argv) == 2 else ROOT
    try:
        return check(root)
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        print(f"shell syntax check: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
