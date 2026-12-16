#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Extract a private AX3000T sysupgrade build for product-boot.sh."""
import hashlib
import json
import lzma
from pathlib import Path
import subprocess
import sys
import tarfile
import zlib

BOARD = 'xiaomi_mi-router-ax3000t'
COMPATIBLE = BOARD.replace('_', ',')


def check(actual, expected, what):
    if actual != expected:
        raise SystemExit(f'{what}: expected {expected}, got {actual}')


def digest(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def get(file, node, key, fmt='s'):
    return subprocess.check_output(['fdtget', '-t', fmt, file, node, key], text=True).strip()


def unpack_fit(out):
    fit = out / 'kernel'
    check(get(fit, '/configurations', 'default'), 'config-1', 'FIT default')
    for index, (key, compression) in enumerate([('kernel', 'lzma'), ('fdt', 'none')]):
        name = key + '-1'
        check(get(fit, '/configurations/config-1', key), name, key)
        node = '/images/' + name
        check(get(fit, node, 'compression'), compression, name)
        check(get(fit, node, 'arch'), 'arm64', name)
        check(get(fit, node, 'type'), 'kernel' if index == 0 else 'flat_dt', name)
        dest = out / name
        subprocess.run(['dumpimage', '-T', 'flat_dt', '-p', str(index), '-o', dest, fit],
                       stdout=subprocess.DEVNULL, check=True)
        data = dest.read_bytes()
        for slot, algo, value in [(1, 'crc32', zlib.crc32(data).to_bytes(4, 'big')),
                                  (2, 'sha1', hashlib.sha1(data).digest())]:
            child = f'{node}/hash-{slot}'
            check(get(fit, child, 'algo'), algo, child)
            raw = get(fit, child, 'value', 'bx')
            check(bytes(int(x, 16) for x in raw.split()), value, child)
    for prop in ('load', 'entry'):
        check(get(fit, '/images/kernel-1', prop, 'x'), '48000000', prop)
    check(get(out / 'fdt-1', '/', 'compatible').split()[0], COMPATIBLE, 'DTB')
    (out / 'Image').write_bytes(lzma.decompress((out / 'kernel-1').read_bytes(), format=lzma.FORMAT_ALONE))


def main(tree, out, ops):
    out.mkdir()
    host = tree / 'staging_dir/host/bin'
    prefix = tree / 'bin/targets/mediatek/filogic' / f'openwrt-mediatek-filogic-{BOARD}'
    image = Path(f'{prefix}-squashfs-sysupgrade.bin')
    meta = json.loads(subprocess.check_output([host / 'fwtool', '-i', '/dev/stdout', image]))
    check(meta['supported_devices'], [COMPATIBLE], 'supported devices')
    for key, value in [('version', '25.12.6'), ('target', 'mediatek/filogic'), ('board', BOARD)]:
        check(meta['version'][key], value, key)
    with tarfile.open(image, 'r:') as tar:
        base = 'sysupgrade-' + BOARD
        check(sorted(tar.getnames()), [base, base + '/CONTROL', base + '/kernel', base + '/root'], 'tar')
        check(tar.extractfile(base + '/CONTROL').read().strip(), f'BOARD={BOARD}'.encode(), 'CONTROL')
        for part in ('kernel', 'root'):
            (out / part).write_bytes(tar.extractfile(f'{base}/{part}').read())
    unpack_fit(out)
    build, = tree.glob('build_dir/target-*/linux-mediatek_filogic')
    elf = build / 'vmlinux.debug'
    objcopy, = tree.glob('staging_dir/toolchain-*/bin/aarch64-openwrt-linux-musl-objcopy')
    # target/install leaves the initramfs variant in linux-*/arch/arm64/boot.
    subprocess.run([objcopy, '-O', 'binary', '-R', '.note', '-R', '.note.gnu.build-id', '-R',
                    '.comment', '-S', elf, out / 'rebuilt'], check=True)
    symbols = subprocess.check_output(['nm', elf], text=True).splitlines()
    check([s.split()[-1] for s in symbols if ' mtk_soc_wed_ops' in s], [ops], 'WED provider')
    for part, reference in [('Image', build / 'Image'), ('Image', out / 'rebuilt'),
                            ('fdt-1', build / 'image-mt7981b-xiaomi-mi-router-ax3000t.dtb')]:
        check(digest(out / part), digest(reference), reference)
    # OpenWrt scripts/sysupgrade-tar.sh uses dd bs=1024 conv=sync.
    squash = (build / 'root.squashfs').read_bytes()
    padded = squash + bytes(-len(squash) % 1024)
    check(digest(out / 'root'), hashlib.sha256(padded).hexdigest(), 'padded root')
    abi = (build / 'linux-6.12.112/.vermagic').read_text().strip()
    manifest = prefix.with_suffix('.manifest').read_text().splitlines()
    check([s for s in manifest if s.startswith('kernel - ')], [f'kernel - 6.12.112~{abi}-r1'], 'ABI')
    (out / 'packages').write_text('\n'.join(s for s in manifest if not s.startswith('kernel - ')))
    root = out / 'fs'
    subprocess.run([host / 'unsquashfs4', '-no-progress', '-d', root, out / 'root',
                    'bin/busybox', 'lib', 'usr/lib', 'usr/sbin/nft', 'etc/modules.d/mt7915e'], check=True)
    check((root / 'etc/modules.d/mt7915e').read_text().strip(), 'mt7915e', 'autoload')
    for name in ('wo', 'wm', 'wa', 'rom_patch'):
        path = f'lib/firmware/mediatek/mt7981_{name}.bin'
        pattern = 'linux-firmware-*/ipkg-*/mt7981-wo-firmware' if name == 'wo' else \
                  'linux-mediatek_filogic/mt76-*/ipkg-*/kmod-mt7981-firmware'
        source, = build.parent.glob(f'{pattern}/{path}')
        check(digest(root / path), digest(source), path)
    for file in [image, out / 'Image', out / 'fdt-1', root / 'usr/sbin/nft',
                 *sorted(root.glob('lib/firmware/mediatek/mt7981_*.bin'))]:
        print(digest(file), file.name)
    # Same bytes exposed by Linux ksysfs.c via /sys/kernel/notes.
    notes = out / 'notes'
    subprocess.run([objcopy, '-j', '.notes', '-O', 'binary', elf, notes], check=True)
    if not notes.stat().st_size:
        raise SystemExit('missing kernel notes')
    modules = root / 'lib/modules/6.12.112'
    files = [notes, *(modules / name for name in ('mt76.ko', 'mt76-connac-lib.ko', 'mt7915e.ko'))]
    identity = dict(image=digest(image), kernel='6.12.112', files={f.name: digest(f) for f in files})
    (out / 'identity.json').write_text(json.dumps(identity, indent=2) + '\n')
    print('WED-IMAGE-PASS', ops)


if __name__ == '__main__':
    main(Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3])
