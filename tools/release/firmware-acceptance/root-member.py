#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Verify the exact OpenWrt sysupgrade member from mksquashfs -nopad."""
from pathlib import Path
import argparse
import hashlib
import json
import struct


def verify(raw, member):
    if len(raw)<96 or raw[:4]!=b'hsqs' or struct.unpack_from('<H',raw,28)[0]!=4:
        raise ValueError('not the expected v4 SquashFS')
    used,=struct.unpack_from('<Q',raw,40)
    if used!=len(raw):
        raise ValueError(f'not an unpadded source SquashFS: bytes_used={used}, file={len(raw)}')
    # scripts/sysupgrade-tar.sh: dd bs=1024 conv=sync for a plain SquashFS.
    pad=(-used)%1024
    if len(member)!=used+pad:
        raise ValueError(f'packaged size {len(member)} != expected {used}+{pad}')
    if member[:used]!=raw:
        raise ValueError('packaged filesystem bytes differ')
    if member[used:]!=bytes(pad):
        raise ValueError('nonzero sysupgrade alignment bytes')
    return {'squashfs_bytes':used,'padding_zero_bytes':pad,'member_bytes':len(member),
            'squashfs_sha256':hashlib.sha256(raw).hexdigest(),
            'member_sha256':hashlib.sha256(member).hexdigest()}


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('raw',type=Path);p.add_argument('member',type=Path)
    a=p.parse_args()
    print(json.dumps(verify(a.raw.read_bytes(),a.member.read_bytes()),sort_keys=True))
