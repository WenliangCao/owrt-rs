"""Rebuild source controls, call image libraries, count guest PCs. No router."""
import csv
import os
from pathlib import Path
import re
import subprocess as sp


LAB = Path(__file__).resolve().parent
FLAGS = ['-Os', '-mcpu=cortex-a53', '-fno-lto', '-fPIC', '-ffunction-sections',
         '-fdata-sections', '-fno-plt', '-Wall', '-Wextra', '-Werror']
DSO_FLAGS = ['-shared', '-Wl,-soname,libsetlbf.so,-z,now,-z,relro,-z,noexecstack']
OPS = 'memcmp memrchr script_hexlify nla_ok nlmsg_ok nla_find ucv_type adler32_z cw2ecw olbc_rates strlen strcmp strncmp'.split()
ROLES = ['image', 'ref', 'alt', 'asm']


def table(out, name, columns, rows):
    with (out / name).open('w', newline='') as fp:
        w = csv.writer(fp, delimiter='\t', lineterminator='\n')
        w.writerow(columns.split())
        w.writerows(rows)


def source_controls(archives, tmp):
    def fetch(name, entry, *spans):
        path = next(p for p in archives if p.name.startswith(name + '-'))
        s = sp.check_output(['tar', '-xOf', path.resolve(), '--wildcards',
                             '*/' + entry]).decode().splitlines()
        return ''.join('\n'.join(s[a - 1:b]) + '\n' for a, b in spans)

    # Original function bodies; minimal translation unit + private names.
    # No upstream build scripts or configure stage are executed.
    text = '#include <linux/netlink.h>\n#include <stddef.h>\n#include <stdint.h>\n'
    text += '#define __memrchr ref_memrchr\n#define nla_next ref_nla_next\n'
    text += ''.join(f'#define {k} ref_{k}\n' for k in OPS)
    text += fetch('musl', 'src/string/strlen.c', (3, 22))
    text += fetch('musl', 'src/string/strcmp.c', (3, 7))
    text += fetch('musl', 'src/string/strncmp.c', (3, 9))
    text += fetch('musl', 'src/string/memcmp.c', (3, 8))
    text += fetch('musl', 'src/string/memrchr.c', (3, 9))
    text += fetch('odhcp6c', 'src/script.c', (31, 31), (87, 95))
    text += fetch('libnl-tiny', 'include/netlink/attr.h', (167, 170), (859, 862))
    text += fetch('libnl-tiny', 'attr.c', (401, 408), (426, 432), (584, 594))
    text += fetch('libnl-tiny', 'msg.c', (188, 195))
    text += fetch('ucode', 'include/ucode/types.h', (32, 54))
    text += fetch('ucode', 'types.c', (41, 50))
    text += '_Static_assert(sizeof(uc_value_t)==4, "ucode layout");\n'
    text += '#define ZEXPORT\ntypedef unsigned long uLong;\ntypedef unsigned char Bytef;\n'
    text += '#define Z_NULL NULL\ntypedef size_t z_size_t;\n'
    text += fetch('zlib', 'adler32.c', (10, 125))
    text += fetch('hostapd', 'src/drivers/driver_nl80211_capa.c', (1689, 1700)).replace('static int', 'int')
    text += fetch('hostapd', 'src/ap/sta_info.h', (55, 55))
    text += '_Static_assert(WLAN_SUPP_RATES_MAX == 32, "rate array");\n'
    text += 'struct rates { unsigned char supported_rates[WLAN_SUPP_RATES_MAX]; };\n'
    text += 'int olbc_rates(const struct rates *ap) { int i;\n'
    text += fetch('hostapd', 'src/ap/ap_list.c', (43, 50))
    (tmp / 'ref.c').write_text(text)
    (tmp / 'setbuf.c').write_text(fetch('procd', 'service/setlbf.c', (1, 6)))


def build(archives, tmp, sdk):
    os.environ['STAGING_DIR'] = str(sdk.parent)
    cc = str(sdk / 'bin/aarch64-openwrt-linux-musl-gcc')
    version = sp.check_output([cc, '--version']).decode().splitlines()[0]
    if '14.3.0' not in version or '981c978eff' not in version:
        raise ValueError(version)
    source_controls(archives, tmp)
    for k in ['diff.c', 'gate.S', 'leaves.S', 'control.c', 'ref.c']:
        p = (tmp if k == 'ref.c' else LAB) / k
        extra = ['-Wno-parentheses'] if k == 'ref.c' else []  # untouched musl HASZERO macro
        sp.run([cc, *FLAGS, *extra, '-c', p, '-o', tmp / (p.stem + '.o')], check=True)
    for name in ['c', 'S']:
        p = (tmp if name == 'c' else LAB) / ('setbuf.' + name)
        sp.run([cc, *FLAGS, *DSO_FLAGS, p, '-o', tmp / (name + '.so')], check=True)
    link = [cc, *FLAGS, '-no-pie', '-Wl,-z,noexecstack', '-o', tmp / 'probe']
    link.extend(tmp / (k + '.o') for k in ['diff', 'gate', 'ref', 'control'])
    sp.run([*link, tmp / 'leaves.o'], check=True)
    return link


def emulator(root):
    # No host preload. No daemon. Run as an unprivileged user in a disposable sandbox.
    return [os.environ.get('QEMU', 'qemu-aarch64'), '-cpu', 'cortex-a53',
            '-L', root, '-E', f'LD_LIBRARY_PATH={root}/lib:{root}/usr/lib']


def symbols(path, dynamic=False):
    args = ['readelf', '-DsW' if dynamic else '-sW', path]
    for row in sp.check_output(args, text=True).splitlines():
        fields = row.split()
        if len(fields) >= 8 and fields[0].endswith(':') and fields[0][:-1].isdigit():
            _, addr, size, kind, _, _, ndx, name = fields[:8]
            yield name.split('@')[0], int(addr, 16), int(size, 0), kind, ndx


def defined(path, dynamic=False):
    return {k: (a, n) for k, a, n, _, sec in symbols(path, dynamic) if sec != 'UND'}


def trace(q, tmp, probe, local):
    pcs = tmp / 'pcs'
    got = sp.run([*q, '-one-insn-per-tb', '-d', 'exec,nochain', '-D', pcs,
                  probe, 'trace'], check=True, capture_output=True, text=True, timeout=90)
    entry, leave = local['gate_call'][0], local['gate_exit'][0]
    records, active = [], None
    with pcs.open('rb') as fp:
        for line in fp:
            if not line.startswith(b'Trace '):
                continue
            pc = int(line.split(b'/')[1], 16)
            if pc == entry:
                assert active is None
                active = []
            elif pc == leave:
                assert active
                records.append((active[0], len(active)))
                active = None
            elif active is not None:
                active.append(pc)
    assert active is None
    result = {}
    for line, (first, count) in zip(got.stdout.splitlines(), records, strict=True):
        k, label, v, addr = line.split('\t')
        assert first == int(addr, 16)
        if k == 'cal':
            assert count == {'one': 1, 'six': 6}[label]
            continue
        if v != 'image':
            assert first == local[v + '_' + k][0]
        cell = result.setdefault((k, label), {})
        assert v not in cell
        cell[v] = count
    assert len(records) == 546 and len(result) == 158
    return result


def negative_controls(q, tmp, link):
    # Change only a result bit, predicate, constant or index, never a buffer bound.
    mutations = [
        ('memcmp', 'x5, x5, #56', 'x5, x5, #48'),
        ('memrchr', 'x3, x3, #15', 'x3, x3, #14'),
        ('script_hexlify', '0123456789abcdef', '0123456789abCdef'),
        ('nla_ok', 'ok nla_ok, ldrh, 4', 'ok nla_ok, ldrh, 5'),
        ('nlmsg_ok', 'ok nlmsg_ok, ldr, 16', 'ok nlmsg_ok, ldr, 17'),
        ('nla_find', 'w4, w4, #0x3fff', 'w4, w4, #0x7fff'),
        ('ucv_type', 'w1, w1, #15', 'w1, w1, #7'),
        ('cw2ecw', 'mov     w0, #32', 'mov     w0, #31'),
        ('olbc_rates', 'v3.16b, #12', 'v3.16b, #13'),
        ('strlen', 'sub     x0, x0, #1', 'sub     x0, x0, #2'),
        ('strcmp', 'sub     w0, w2, w3', 'sub     w0, w3, w2'),
        ('strncmp', '2:  mov     w0, w5', '2:  neg     w0, w5'),
        ('adler32_z', '.byte 16,15,14', '.byte 15,15,14'),
    ]
    text = (LAB / 'leaves.S').read_text()
    for k, a, b in mutations:
        assert text.count(a) == 1
        (tmp / 'mut.S').write_text(text.replace(a, b))
        sp.run([*link, tmp / 'mut.S', '-o', tmp / 'mut'], check=True)
        run = sp.run([*q, tmp / 'mut'], capture_output=True, text=True, timeout=60)
        match = re.search(rf'^mismatch {k} asm case (\d+)$', run.stderr, re.M)
        assert run.returncode == 3 and match, (k, run.stderr)
        yield k, a, b, int(match[1])


def experiment(archives, tmp, sdk, root, out):
    link = build(archives, tmp, sdk)
    probe = tmp / 'probe'
    q = emulator(root)
    got = sp.run([*q, probe], check=True, capture_output=True, text=True, timeout=90)
    counts = dict(row.split('\t') for row in got.stdout.splitlines())
    assert list(counts) == OPS
    image = {}
    for row in got.stderr.splitlines():
        _, k, path, offset = row.split('\t')
        p = root / path.lstrip('/') if path.startswith('/lib/') else Path(path)
        assert p.resolve().is_relative_to(root)
        a, n = defined(p, True)[k]
        assert a == int(offset, 16) and n > 0
        image[k] = (str(p.resolve().relative_to(root)), offset, n)
    assert set(image) == set(OPS) - {'script_hexlify', 'cw2ecw', 'olbc_rates'}
    local = defined(probe)
    sizes = [[k, counts[k], *image.get(k, ('-', '-', '-')),
              *(local.get(v+'_'+k, (0, '-'))[1] for v in ROLES[1:])] for k in OPS]
    table(out, 'leaves.tsv', 'symbol cases file offset_hex image_B ref_B alt_B asm_B', sizes)
    measured = trace(q, tmp, probe, local)
    assert measured == trace(q, tmp, probe, local)
    table(out, 'guest.tsv', 'symbol fixture image ref alt asm',
          ([*key, *(row.get(v, '-') for v in ROLES)] for key, row in measured.items()))
    rows = []
    for name, p in [('none', None), ('image', root / 'lib/libsetlbf.so'),
                    ('ref', tmp / 'c.so'), ('asm', tmp / 'S.so')]:
        option = ['-E', f'LD_PRELOAD={p}'] if p else []
        raw = sp.check_output([*q, *option, probe, 'pipe'], timeout=10)
        assert raw == (b'Q' if p else b'')
        size = defined(p)['setlbf' if name == 'ref' else 'start'][1] if name in ('ref', 'asm') else '-'
        rows.append([name, raw.hex() or '-', size])
    table(out, 'constructor.tsv', 'variant pipe_hex constructor_B', rows)
    table(out, 'negative.tsv', 'symbol from to caught_at_case', negative_controls(q, tmp, link))
    print(sum(map(int, counts.values())), 'cases;', len(measured), 'paths twice; 13/13 mutants detected')


def applications(root, tmp, out):
    """Count actual entry PCs in unmodified, strictly local image clients.

    The first guest PC is the ELF entry in the musl interpreter. Obtain other
    DSO biases from that run's QEMU guest openat/mmap records, never another
    run's ASLR or host PCs. Only the bounded, call-free leaves below.
    """
    import collections
    import struct
    q = emulator(root)
    q[-1] = "LD_LIBRARY_PATH=/lib:/usr/lib"
    lib = root / 'lib/libc.so'
    interp = struct.unpack_from('<Q', lib.read_bytes(), 24)[0]
    us = 'libucode.so.20230711'
    symbols_by_file = {lib.name: defined(lib, True), us: defined(root/'usr/lib'/us, True)}
    data = b''.join(b'lan%03d\t2001:db8::%x\n' % (i, i) for i in range(63, -1, -1))
    cases = [
        ('sort', 'bin/busybox', ['sort'], data, b''.join(sorted(data.splitlines(True)))),
        ('grep', 'bin/busybox', ['grep', '-F', 'lan004'], data, b'lan004\t2001:db8::4\n'),
        ('json', 'usr/bin/jsonfilter', ['-e', '@.lan.proto'], b'{"lan":{"proto":"static"}}', b'static\n'),
        ('vm', 'usr/bin/ucode', ['-e', 'let a = []; for (let i=0;i<32;i++) push(a, {index:i}); print(length(a));'], b'', b'32')
    ]
    rows = []
    for case, binary, args, stdin, expected in cases:
        log = tmp / 'activation.log'
        run = sp.run([*q, '-one-insn-per-tb', '-d', 'exec,nochain', '-strace', '-D', log,
                      binary, *args], cwd=root, input=stdin, capture_output=True, check=True, timeout=90)
        assert run.stdout == expected and not run.stderr, (case, run.stdout, run.stderr)
        counts, base, fds = collections.Counter(), {}, {}
        with log.open('rb') as fp:
            for line in fp:
                if line.startswith(b'Trace '):
                    pc = int(line.split(b'/')[1], 16)
                    if not base:
                        base[lib.name] = pc - interp
                    counts[pc] += 1
                elif b'openat(' in line:
                    found = re.search(rb'openat\([^,]*,"([^"]+)",.*\) = (\d+)', line)
                    if found:
                        fds[found[2]] = Path(found[1].decode()).name
                elif b'mmap(NULL,' in line and b'PROT_EXEC' in line:
                    found = re.search(rb'MAP_PRIVATE,(\d+),0\) = (0x[\da-f]+)', line)
                    if found and fds.get(found[1]) == us:
                        base[us] = int(found[2], 16)
        assert base[lib.name] % 4096 == 0
        assert (us in base) == (case == 'vm')
        for dso, k in [(lib.name, name) for name in ('memcmp', 'memrchr', 'strlen', 'strcmp', 'strncmp')] + [(us, 'ucv_type')]:
            if dso not in base:
                continue
            offset, length = symbols_by_file[dso][k]
            first = base[dso] + offset
            body = sum(counts[pc] for pc in range(first, first+length, 4))
            # The memcmp loop back-edge targets entry itself. For these
            # call-free functions count executions of RET instead.
            blob = (lib if dso == lib.name else root/'usr/lib'/us).read_bytes()
            returns = [pc for pc in range(offset, offset+length, 4)
                       if blob[pc:pc+4] == b'\xc0\x03\x5f\xd6']
            assert len(returns) == 1
            calls = counts[base[dso]+returns[0]]
            # Instruction-accounting models for these exact image offsets.
            # Not execution of an interposed libc or a prediction of cycles.
            alt = '-'
            if k == 'strlen':
                assert offset == 0x5f9d4
                length = counts[first+8] + 8*counts[first+44] + counts[first+72]
                alt = 6*calls + 2*length
            if k == 'strcmp':
                assert offset == 0x5f67c
                alt = 2*calls + 5*counts[first+4]
            if k == 'ucv_type':
                assert offset == 0x1b518
                alt = 4*calls + 3*counts[first+16]
            rows.append([case, k, calls, body, counts.total(), alt])
    assert rows[-1][2] > 0
    table(out, 'activation.tsv', 'client leaf returns guest_in_leaf guest_total asm_model', rows)


def streams(archives, tmp, sdk, root, out):
    """Distinguish a fast leaf from the wrapper a client actually uses."""
    from collections import Counter
    import struct
    import zlib
    os.environ['STAGING_DIR'] = str(sdk.parent)
    cc = sdk / 'bin/aarch64-openwrt-linux-musl-gcc'
    zsrc = next(p for p in archives if p.name.startswith('zlib-'))
    for header in ['zlib.h', 'zconf.h']:
        (tmp / header).write_bytes(sp.check_output(['tar', '-xOf', zsrc.resolve(), '--wildcards', '*/' + header]))
    sp.run([cc, *FLAGS, '-I', tmp, LAB/'stream.c', '-o', tmp/'stream'], check=True)
    libz = root / 'usr/lib/libz.so.1.3.1'
    sym = defined(libz, True)
    elf = libz.read_bytes()
    crc, size = sym['crc32_z']
    crc32x = [a for a in range(crc, crc+size, 4)
              if struct.unpack_from('<I', elf, a)[0] & 0xffe0fc00 == 0x9ac04c00]
    assert len(crc32x) == 7
    rows = []
    for enc, dec in [(-15, -15), (31, 31), (15, 15), (31, 47), (15, 47)]:
        compressor = zlib.compressobj(wbits=enc)
        data = bytes((i*197+41) & 255 for i in range(4096))
        packed = compressor.compress(data) + compressor.flush()
        log = tmp / 'stream.log'
        raw = sp.check_output([*emulator(root), '-one-insn-per-tb', '-d', 'exec,nochain', '-D', log,
                               tmp/'stream', str(dec)], input=packed, timeout=60)
        base = int(raw, 16)
        with log.open('rb') as fp:
            visits = Counter(int(s.split(b'/')[1], 16)-base for s in fp if s.startswith(b'Trace '))
        metrics = []
        for k in ('adler32_z', 'crc32_z'):
            a, n = sym[k]
            metrics.extend([visits[a], sum(visits[i] for i in range(a, a+n, 4))])
        rows.append([enc, dec, *metrics, sum(visits[i] for i in crc32x)])
    assert rows[1][-1] and rows[2][2] and not rows[2][-1]
    table(out, 'streams.tsv', 'encode decode adler_entries adler_guest crc_entries crc_guest crc32x_guest', rows)
