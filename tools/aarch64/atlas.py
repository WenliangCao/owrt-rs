"""Static inventory for exactly the two pinned images. Not a general ELF reader."""
import collections
import hashlib
import json
import os
import struct
import subprocess as sp
import tarfile

from measure import OPS, symbols, table


def digest(b):
    return hashlib.sha256(b).hexdigest()


def unpack(inputs, tmp):
    roots = []
    for label in ('v041', 'stock'):
        with tarfile.open(inputs[label + '.bin']) as t:
            image = tmp / (label + '.sq')
            image.write_bytes(t.extractfile('sysupgrade-xiaomi_mi-router-ax3000t/root').read())
        root = tmp / label
        sp.run(['unsquashfs', '-processors', '1', '-no-xattrs', '-no-progress',
                '-excludes', '-d', root, image, 'dev/console'], check=True, stdout=sp.DEVNULL)
        roots.append(root)
    return roots


def packages(root):
    installed, owners = {}, {}
    for block in (root / 'lib/apk/db/installed').read_text().strip().split('\n\n'):
        fields = [line.split(':', 1) for line in block.splitlines()]
        info = dict(fields)
        name = info['P']
        assert name not in installed
        installed[name] = info['V']
        for k, v in fields:
            if k == 'F':
                directory = v
            if k == 'R':
                path = (directory + '/' + v).lstrip('/')
                assert path not in owners
                owners[path] = name
    return installed, owners


def paths(root):
    return {str(p.relative_to(root)): p for p in root.rglob('*') if p.is_symlink() or p.is_file()}


def sig(p):
    if p is None:
        return '-'
    return '->' + os.readlink(p) if p.is_symlink() else digest(p.read_bytes())


def asset(path, file, rust, overrides):
    if path in rust:
        return 'rust'
    if path.startswith('usr/libexec/owrt-stock/'):
        return 'rescue'
    if file.is_symlink():
        return 'link'
    if path in overrides:
        return 'patched-ko'
    if path.endswith('.ko'):
        return 'ko'
    data = file.read_bytes()
    if data.startswith(b'\x7fELF'):
        return 'dso' if '.so' in file.name else 'program'
    if path.startswith('lib/firmware/'):
        return 'firmware'
    first = data.partition(b'\n')[0]
    if path.endswith(('.uc', '.ut')) or (first.startswith(b'#!') and b'ucode' in first):
        return 'vm'
    if path.endswith('.js'):
        return 'js'
    if (path.endswith('.sh') or first.startswith(b'#!') or
            path.startswith(('etc/uci-defaults/', 'etc/hotplug.d/', 'etc/board.d/', 'lib/preinit/'))):
        return 'script'
    return 'other'


def ranges(data, module, funcs):
    if module:
        shoff = struct.unpack_from('<Q', data, 40)[0]
        seen = set()
        for name, pos, size, _, sec in funcs:
            if not sec.isdigit() or not size:
                continue
            flags, _, offset, limit = struct.unpack_from('<4Q', data, shoff + int(sec)*64 + 8)
            assert flags & 4 and size % 4 == 0 and pos + size <= limit
            key = sec, pos, size
            if key not in seen:
                yield sec, pos, data[offset+pos:offset+pos+size], name
                seen.add(key)
        return
    names = {pos: name for name, pos, _, _, sec in funcs if sec != 'UND'}
    phoff = struct.unpack_from('<Q', data, 32)[0]
    phnum = struct.unpack_from('<H', data, 56)[0]
    segments = [struct.unpack_from('<II6Q', data, phoff + i*56) for i in range(phnum)]
    _, _, head, va, _, length, _, _ = next(s for s in segments if s[0] == 0x6474e550)
    # This pinned build: EH table = datarel sdata4 pairs; FDE PCs are
    # pcrel sdata4. Check every FDE against the independent table key.
    assert data[head:head+4] == b'\x01\x1b\x03\x3b'
    count = struct.unpack_from('<I', data, head+8)[0]
    assert 12 + count*8 <= length
    for i in range(count):
        rel, fde = struct.unpack_from('<ii', data, head+12+i*8)
        start, size = struct.unpack_from('<iI', data, head+fde+8)
        assert fde+8+start == rel and size and size % 4 == 0
        addr = va+rel
        _, _, off, base, _, _, _, _ = next(s for s in segments if
            s[0] == 1 and s[1] & 1 and s[3] <= addr and addr+size <= s[3]+s[5])
        index = off + addr - base
        yield 'VA', addr, data[index:index+size], names.get(addr, '-')


def shape(code):
    # A backwards local edge is not a proof of a hot loop, boundedness,
    # safety, or even reachability. Relocations in ET_REL are not applied.
    back = calls = exits = returns = 0
    for i, (w,) in enumerate(struct.iter_unpack('<I', code)):
        if w >> 26 == 0b100101 or w & 0xfffffc1f == 0xd63f0000:  # bl, blr
            calls += 1
        elif w & 0xfffffc1f == 0xd65f0000:
            returns += 1
        elif w & 0xfffffc1f == 0xd61f0000 or w & 0xffe0001f == 0xd4000001:
            exits += 1  # br, svc
        else:
            if w >> 26 == 0b000101:
                bits, raw = 26, w
            elif w & 0x7e000000 == 0x34000000 or w & 0xff000010 == 0x54000000:
                bits, raw = 19, w >> 5
            elif w & 0x7e000000 == 0x36000000:
                bits, raw = 14, w >> 5
            else:
                continue
            sign = 1 << (bits-1)
            target = i + (raw & (sign-1)) - (raw & sign)
            back += 0 <= target < i
            exits += target < 0 or 4*target >= len(code)
    return back, calls, exits, returns, int(bool(back and returns and not calls and not exits))


def check_local_hex(program, rows):
    """Fingerprint a *likely* local script_hexlify, not an exported symbol.

    There is no symbol table. Check the FDE, two input reads per byte, table
    address construction, alphabet, and direct BLs in this exact ET_EXEC.
    """
    base = 0x400000
    va = 0x40a66c
    elf = program.read_bytes()
    ph = struct.unpack_from('<Q', elf, 32)[0]
    count = struct.unpack_from('<H', elf, 56)[0]
    loads = [struct.unpack_from('<II6Q', elf, ph + i*56) for i in range(count)]
    limit, = [s[5] for s in loads if s[0] == 1 and s[1] & 1 and s[2] == 0 and s[3] == base]
    assert any(r[:5] == ['usr/sbin/odhcp6c', 'VA', '40a66c', 80, '-'] for r in rows)
    words = struct.unpack_from('<20I', elf, va - base)
    assert (words[0], words[1], words[3]) == (0x90000024, 0x913a0884, 0x91020084)
    lut = 0x40e000 + 0xe82 + 0x80 - base
    assert elf[lut:lut+17] == b'0123456789abcdef\x00'
    assert words[10] == words[14] == 0x38636826
    sites = []
    for pos in range(0, limit - 3, 4):
        word, = struct.unpack_from('<I', elf, pos)
        if word >> 26 == 0b100101:
            target = base + pos + 4*((word & 0x1ffffff) - (word & 0x2000000))
            if target == va:
                sites.append(base + pos)
    assert sites == [0x40ac38, 0x40aca0, 0x40c200, 0x40c3d0]


def inventory(root, stock, manifest, out):
    current, old = paths(root), paths(stock)
    apk, owner = packages(root)
    base_apk, base_owner = packages(stock)
    assert (len(current), len(old), len(apk)) == (1151, 1094, 165)
    assert owner.keys() <= current.keys() and base_owner.keys() <= old.keys()
    info = json.loads(manifest.read_text())
    rust = {v['path'].lstrip('/'): v for v in info['components'].values()}
    assert len(rust) == 11
    for key, spec in rust.items():
        assert sig(current[key]) == spec['rust_sha256']
        assert sig(current[spec['recovery_path'].lstrip('/')]) == sig(old[key]) == spec['stock_sha256']
    for key, spec in info['kernel_module_overrides'].items():
        assert sig(current[key]) == spec['replacement_sha256']
        assert sig(old[key]) == spec['stock_sha256']
    files, objects, functions, kernel, imports = [], [], [], [], []
    dep = collections.defaultdict(list)
    exports, dependencies = [], []
    kinds = collections.defaultdict(collections.Counter)
    interesting = set(OPS) | {'crc32', 'crc32_z', 'adler32', 'memchr', 'b64_encode', 'nla_next'}
    for path in sorted(current.keys() | old.keys()):
        p = current.get(path)
        kind = asset(path, p, rust, info['kernel_module_overrides']) if p else 'removed'
        role = owner.get(path, '-')
        kinds[role][kind] += 1
        blob = sig(p)
        change = ('removed' if not p else 'added' if path not in old else
                  'same' if blob == sig(old[path]) else 'different')
        files.append([path, role, base_owner.get(path, '-'), kind, change, blob])
        if not p or p.is_symlink() or not p.read_bytes().startswith(b'\x7fELF'):
            continue
        data = p.read_bytes()
        assert data[4:6] == b'\x02\x01' and struct.unpack_from('<H', data, 18)[0] == 183
        module = path.endswith('.ko')
        sym = [s for s in symbols(p, not module) if s[3] == 'FUNC']
        defined = sum(s[4] != 'UND' for s in sym)
        used = sorted({s[0] for s in sym if s[4] == 'UND'})
        for symbol in used:
            imports.append([path, kind, symbol])
            if not module and symbol in interesting:
                dep[symbol].append((kind, path))
        rows = kernel if module else functions
        if not module and kind != 'rust':
            dynamic = sp.check_output(['readelf', '-dW', p], text=True)
            dependencies.extend([path, line.partition('[')[2].partition(']')[0]]
                                for line in dynamic.splitlines() if '(NEEDED)' in line)
            ph = struct.unpack_from('<Q', data, 32)[0]
            segments = [struct.unpack_from('<II6Q', data, ph + i*56)
                        for i in range(struct.unpack_from('<H', data, 56)[0])]
            for symbol, addr, n, _, sec in sym:
                if sec == 'UND' or not n:
                    continue
                seg = next(seg for seg in segments if seg[0] == 1 and seg[1] & 1
                           and seg[3] <= addr and addr+n <= seg[3]+seg[5])
                i = seg[2] + addr - seg[3]
                exports.append([path, symbol, f'{addr:x}', n, *shape(data[i:i+n])])
        count = exposed = screened = 0
        for sec, addr, body, name in ranges(data, module, sym):
            metrics = shape(body)
            count += 1
            exposed += len(body)
            screened += metrics[-1]
            rows.append([path, sec, f'{addr:x}', len(body), name, *metrics])
        objects.append([path, role, kind, change, len(data), defined, len(used), count, exposed,
                        screened, ','.join(sorted(interesting.intersection(used))) or '-'])
    check_local_hex(root / 'usr/sbin/odhcp6c', functions)
    assert len(objects) == 173 and len(functions) == 28578
    table(out, 'files.tsv', 'path owner original kind stock_delta sha256_or_link', files)
    table(out, 'objects.tsv', 'path owner kind stock_delta file_B defined_FUNC undefined_unique ranges range_B screen selected_imports', objects)
    table(out, 'exports.tsv', 'path symbol start_hex bytes backedges calls exits returns screen', exports)
    table(out, 'dependencies.tsv', 'path needed', dependencies)
    by_name = collections.defaultdict(list)
    for path, kind, symbol in imports:
        if kind in ('program', 'dso'):
            by_name[symbol].append(path)
    linked = sorted(([p, s, a, n, len(by_name[s])] for p, s, a, n, *m in exports
                     if m[-1] and by_name[s] and not p.startswith('usr/libexec/owrt-stock/')),
                    key=lambda r: (-r[-1], r[0], r[1]))
    table(out, 'linked.tsv', 'path symbol start_hex bytes non_rescue_importers', linked)
    table(out, 'imports.tsv', 'path kind symbol', imports)
    for name, rows in (('user', functions), ('modules', kernel)):
        table(out, name + '-ranges.tsv', 'path section start_hex bytes label backedges calls exits returns screen', rows)
    table(out, 'edges.tsv', 'symbol non_rescue rescue non_rescue_paths',
          ([k, sum(c != 'rescue' for c, p in dep[k]), sum(c == 'rescue' for c, p in dep[k]),
            ','.join(p for c, p in dep[k] if c != 'rescue') or '-'] for k in sorted(interesting)))
    table(out, 'packages.tsv', 'package release stock owned_paths path_types',
          ([k, apk.get(k, '-'), base_apk.get(k, '-'), kinds[k].total(),
            ','.join(f'{a}:{n}' for a, n in sorted(kinds[k].items())) or '-']
           for k in sorted(set(apk) | set(base_apk))))
    print('image / stock:', len(current), len(old), 'APKs:', len(apk), len(base_apk))
    print('user FDEs:', len(functions), 'module ranges:', len(kernel))
