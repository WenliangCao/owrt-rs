#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""After the real APK transaction and again on the final unpacked image."""
from pathlib import Path
import hashlib
import os
import runpy
import stat
import sys

if not __debug__:
    raise SystemExit('package verification requires ordinary Python (no -O)')

payload, root = map(Path, sys.argv[1:])
read = runpy.run_path(str(Path(__file__).with_name('verify-root.py')))['read']
_, owners = read(root)
groups = {}
count = 0
for src in payload.rglob('*'):
    if not (src.is_symlink() or src.is_file()):
        continue
    path = str(src.relative_to(payload)); dst = root/path
    assert owners.get(path) == {'owrt-control-plane'}, (path, owners.get(path))
    assert stat.S_IFMT(src.lstat().st_mode) == stat.S_IFMT(dst.lstat().st_mode), path
    if src.is_symlink():
        assert os.readlink(src) == os.readlink(dst), path
    else:
        assert stat.S_IMODE(src.stat().st_mode) == stat.S_IMODE(dst.stat().st_mode), path
        assert hashlib.file_digest(src.open('rb'),'sha256').digest() == hashlib.file_digest(dst.open('rb'),'sha256').digest(), path
        if src.stat().st_nlink>1:
            groups.setdefault(src.stat().st_ino, set()).add(dst.stat().st_ino)
    count+=1
assert all(len(values)==1 for values in groups.values()), 'native hard-link groups changed'
print(f'{count} uniquely package-owned native paths; {len(groups)} preserved hard-link groups')
