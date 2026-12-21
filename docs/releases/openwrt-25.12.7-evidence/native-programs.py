#!/usr/bin/env python3
"""Compare release program receipts to actual extracted old file and both actual new builds."""
import argparse
import csv
import hashlib
from pathlib import Path
import stat
import struct
import sys
import zipfile


def digest(b):
    return hashlib.sha256(b).hexdigest()


def receipt(text):
    rows = {}
    lines = text.splitlines()
    for line in lines[1:]:
        checksum, name, component, features = line.split()
        assert name not in rows
        rows[name] = (checksum, component, features)
    assert len(rows) == 22
    return lines[0], rows


def segments(image):
    if image[:6] != b'\x7fELF\x02\x01' or struct.unpack_from('<H', image, 18)[0] != 183:
        raise ValueError('not an ELF64 little-endian AArch64 artifact')
    table = struct.unpack_from('<Q', image, 32)[0]
    size, count = struct.unpack_from('<HH', image, 54)
    assert size >= 56 and table + size * count <= len(image)
    rows = []
    for i in range(count):
        fields = struct.unpack_from('<IIQQQQQQ', image, table + size * i)
        if fields[0] == 1:
            offset, length = fields[2], fields[5]
            assert offset + length <= len(image)
            rows.append((fields, digest(image[offset:offset+length])))
    assert rows
    return rows


def report(previous, rom, left, right, out):
    with zipfile.ZipFile(previous) as base, zipfile.ZipFile(left) as a, zipfile.ZipFile(right) as b:
        oldsha, old = receipt(base.read('build.txt').decode())
        current = a.read('programs/build.txt')
        assert current == b.read('programs/build.txt')
        newsha, new = receipt(current.decode())
        assert oldsha == '1f4266b270a38d71bd28ef2a438f5fc5514404e8' and set(old) == set(new)
        paths = {v[0]: [] for v in old.values()}
        for p in rom.rglob('*'):
            if not stat.S_ISREG(p.lstat().st_mode):
                continue
            h = digest(p.read_bytes())
            if h in paths:
                paths[h].append(p.relative_to(rom).as_posix())
        writer = csv.writer(out, delimiter='\t', lineterminator='\n')
        writer.writerow(('name','component','old_sha256','new_sha256','old_bytes','new_bytes',
                         'identity','old_installed_regular_files','old_build_features','new_build_features'))
        for name in sorted(old):
            h, component, feat = old[name]
            hn, cn, fn = new[name]
            assert component == cn
            npath = 'programs/elf/'+name
            img = a.read(npath)
            assert img == b.read(npath) and digest(img) == hn
            sources = sorted(paths[h])
            if name.endswith('.wasm'):
                # The old ZIP retained its raw hash, not the pre-bindgen file.
                assert not sources
                oldlen, same = '-', 'different-raw-Wasm'
            else:
                assert sources
                oldbytes = (rom/sources[0]).read_bytes()
                oldlen = len(oldbytes)
                loads = segments(oldbytes) == segments(img)
                same = ('byte-identical' if h == hn else
                        'different-metadata-identical-PT_LOAD' if loads else 'different-PT_LOAD')
            writer.writerow((name,component,h,hn,oldlen,len(img),same,','.join(sources) or '-',
                             feat,fn))
        print('Old source',oldsha,'new source',newsha,file=sys.stderr)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('previous_image_zip','extracted_previous_root','new_stage_a_zip','new_stage_b_zip'):
        parser.add_argument(name, type=Path)
    p = parser.parse_args()
    report(p.previous_image_zip,p.extracted_previous_root,p.new_stage_a_zip,p.new_stage_b_zip,sys.stdout)
