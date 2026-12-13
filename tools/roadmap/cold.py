"""An optimistic log page model. Logical offsets only; never feed daemon data."""
import csv
import random
import struct
import sys
import zlib

CAP = 2048 * 1024


def model(kind, page):
    rng = random.Random(17)
    logical = bytearray(CAP)
    length = 1023 if kind == 'long' else 128
    stride = 32 + ((length + 4) & ~3)
    records = (CAP - 1) // stride
    for i in range(records):
        if kind in ('opaque', 'long'):
            text = rng.randbytes(length).replace(b'\x00', b'\x01').replace(b'\n', b' ')
        elif kind == 'mixed' and i % 4:
            text = (f'fixture status: slot={i % 32} seq={i} ' + rng.randbytes(32).hex()).encode()
        else:
            text = b'fixture recurring link update'
        header = struct.pack('<IIIIQ8x', length+1, i, 5, 1, 1000*i)
        offset = i * stride
        logical[offset:offset+32+length] = header + text.ljust(length, b' ')
    blocks = []
    for pos in range(0, CAP, page):
        raw = logical[pos:pos+page]
        packed = zlib.compress(raw, 1)
        blocks.append(packed if pos+page < CAP and len(packed) < page else raw)

    # Count bytes an uncached consumer would have to reconstruct to access
    # a single record at a time. A sequential decoder can do much better.
    packed_count = sum(len(x) < page for x in blocks)
    total = sum(map(len, blocks)) + 8 * len(blocks)
    scratch = 2 * page
    decoded = cross = 0
    for row in reversed(range(records)):
        start = row * stride
        i = start // page
        j = (start + stride - 1) // page
        cross += i != j
        pieces = []
        for b in blocks[i:j+1]:
            if len(b) < page:
                decoded += page
                b = zlib.decompress(b)
            if len(b) != page:
                raise ValueError('bad page size')
            pieces.append(b)
        restored = b''.join(pieces)[start % page:start % page + stride]
        if restored != logical[start:start+stride]:
            raise ValueError('cross-page record mismatch')
    return [kind, page, records, packed_count, cross, total, CAP - total - scratch,
            packed_count * page, decoded]


if __name__ == '__main__':
    out = csv.writer(sys.stdout, lineterminator='\n')
    out.writerow(('traffic page_bytes records sealed cross_page indexed_bytes '
                  'saving_after_two_pages sequential_decode_bytes uncached_decode_bytes').split())
    for p in (4096, 16384):
        for k in ('repeated', 'mixed', 'opaque', 'long'):
            out.writerow(model(k, p))
