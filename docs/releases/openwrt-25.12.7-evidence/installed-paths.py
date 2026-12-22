#!/usr/bin/env python3
"""Compare type, mode and bytes for actual APK-owned runtime files in three offline roots.

Usage: python3 installed-paths.py EXTRACTED_STOCK_6 EXTRACTED_STOCK_7 EXTRACTED_SOURCE_OR_NATIVE NEW.tsv.gz
Symlinks compare by original target, not by whatever they point to on the host. For each
row retain mode:SHA256("reg:" + bytes) or mode:SHA256("link:" + target); '-' means absent.
Generated APK state, unowned paths, nodes and timestamps are outside this particular index.
"""
import argparse
from collections import Counter
import csv
import gzip
import hashlib
import io
import os
from pathlib import Path
import runpy
import stat

HERE = Path(__file__).resolve().parents[3] / 'tools/release/25.12.7'
READ = runpy.run_path(str(HERE/'verify-root.py'))['read']
INSIDE = runpy.run_path(str(HERE/'verify-elf.py'))['inside']
DB_DIGESTS = runpy.run_path(str(HERE/'inventory.py'))['DB']
COLUMNS = ('relative_runtime_path', 'owners_25_12_7', 'owners_source', 'old_type_mode_digest',
           'stock_type_mode_digest', 'source_type_mode_digest', 'outcome')


def identity(root, name):
    rel = Path(name)
    if rel.is_absolute() or '..' in rel.parts:
        raise ValueError(f'not a relative package path: {name}')
    p = INSIDE(root, str(rel.parent))/rel.name
    try:
        s = p.lstat()
    except FileNotFoundError:
        return '-'
    if stat.S_ISLNK(s.st_mode):
        data = b'link:'+os.readlink(p).encode()
    elif stat.S_ISREG(s.st_mode):
        data = b'reg:'+p.read_bytes()
    else:
        raise ValueError(f'unsupported type on owned runtime path {name}')
    return oct(stat.S_IMODE(s.st_mode))+':'+hashlib.sha256(data).hexdigest()


def generate(roots, dest):
    for root, digest in zip(roots[:2], DB_DIGESTS, strict=True):
        if hashlib.sha256((root/'lib/apk/db/installed').read_bytes()).hexdigest() != digest:
            raise ValueError(f'not the published stock release in the requested order: {root}')
    if "DISTRIB_RELEASE='25.12.7'" not in (roots[2]/'etc/openwrt_release').read_text().splitlines():
        raise ValueError('not a 25.12.7 source/candidate root')
    owners = [READ(r)[1] for r in roots]
    counts = Counter()
    with dest.open('xb') as raw, gzip.GzipFile(filename='', fileobj=raw, mode='wb',
                                               compresslevel=9, mtime=0) as compressed, \
            io.TextIOWrapper(compressed, encoding='utf-8', newline='') as stream:
        writer = csv.writer(stream, delimiter='\t', lineterminator='\n')
        writer.writerow(COLUMNS)
        for k in sorted(owners[1].keys() | owners[2].keys()):
            if k.split('/')[0] not in {'bin','etc','lib','sbin','usr','www'}:
                continue
            old, stock, built = [identity(r,k) for r in roots]
            if stock == built == '-':
                label = 'both-absent'
            elif built == '-':
                label = 'source-absent'
            elif stock == '-':
                label = 'source-only'
            elif stock == built:
                label = 'common-all' if old == stock else 'stock-new-match'
            elif old == built:
                label = 'stock-old-match-only'
            else:
                label = 'source-distinct'
            counts[label] += 1
            writer.writerow((k, ','.join(sorted(owners[1].get(k,[]))),
                             ','.join(sorted(owners[2].get(k,[]))), old, stock, built, label))
    return counts


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for n in ('stock6','stock7','candidate','output'):
        parser.add_argument(n,type=Path)
    args = parser.parse_args()
    print(generate([r.resolve() for r in (args.stock6,args.stock7,args.candidate)],args.output))
