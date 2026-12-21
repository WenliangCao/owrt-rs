#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Compare the released AX3000T root databases, not all filogic APKs.

Both roots are offline directories extracted from the *stock bootloader*
sysupgrade archives. Fail closed on the two published image database identities.
'source.tsv' is a path-level reproducibility index, not a semantic review.
"""
import argparse
import collections
import hashlib
from pathlib import Path
import subprocess

BASE = ('64900e756efa667774214f9c6b17c113222e01f7', '9b2171e9c4934faed2e074f9075c26686b55b505')
DB = ('a257e33ccb4b80e4db8b920851a5c280c286122db212db889694b85fc6de6855',
      '4d3704271dbf3e1822dbcd039617a5479971cce0c8aa4112659d1648b037898a')


def packages(root, digest):
    data = (root / 'lib/apk/db/installed').read_bytes()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f'not the pinned AX3000T stock package database: {root}')
    result = {}
    for record in data.decode().strip().split('\n\n'):
        fields = collections.defaultdict(list)
        for line in record.splitlines():
            if line[:2] in ('P:', 'V:', 'D:', 'p:'):
                fields[line[0]].append(line[2:])
        [name], [version] = fields['P'], fields['V']
        if name in result:
            raise ValueError(f'duplicate package {name}')
        result[name] = (version, ' '.join(fields['D']), ' '.join(fields['p']))
    return result


def generate(old, new, git):
    prev, now = packages(old, DB[0]), packages(new, DB[1])
    rows = ['package\t25.12.6\t25.12.7\tdependency_declaration_changed\tprovides_changed']
    for name in sorted(prev.keys() | now.keys()):
        a, b = prev.get(name), now.get(name)
        rows.append('\t'.join((name, a[0] if a else '-', b[0] if b else '-',
                              str(a is None or b is None or a[1] != b[1]).lower(),
                              str(a is None or b is None or a[2] != b[2]).lower())))
    # No rename detection: a rename is always precisely a deleted path and
    # an added path. Record complete blob IDs and modes (also handles symlinks).
    raw = subprocess.check_output(['git', '-C', str(git), 'diff', '--raw', '--no-abbrev',
                                   '--no-renames', '-z', *BASE, '--']).decode().split('\0')
    source = ['status\told_mode\tnew_mode\told_blob\tnew_blob\tpath']
    for meta, path in zip(raw[:-1:2], raw[1::2], strict=True):
        om, nm, ob, nb, status = meta.lstrip(':').split()
        if '\t' in path or '\n' in path:
            raise ValueError('path cannot be encoded as TSV')
        source.append('\t'.join((status, om, nm, ob, nb, path)))
    return {'packages.tsv': '\n'.join(rows)+'\n', 'source.tsv': '\n'.join(source)+'\n'}


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    for name in ('old_root', 'new_root', 'upstream_git', 'output'):
        p.add_argument(name, type=Path)
    p.add_argument('--check', action='store_true', help='compare without writing')
    args = p.parse_args()
    for name, result in generate(args.old_root, args.new_root, args.upstream_git).items():
        path = args.output / name
        if args.check:
            if path.read_bytes() != result.encode():
                raise SystemExit(f'{name} differs')
        else:
            path.write_bytes(result.encode())
        print(f'{name}: {len(result.splitlines()) - 1} records; {hashlib.sha256(result.encode()).hexdigest()}')
