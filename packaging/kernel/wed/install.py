#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Install into disposable, OpenWrt-patched Linux and mt76 source trees."""
import argparse
import hashlib
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
DRIVERS = 'drivers/net/ethernet/mediatek'


def patched(tree, name, series, optional=(), compact=False, suffix=""):
    """Validate the entire series on a copy before writing either source tree.

    A later patch can edit an earlier patch's context. Undo in reverse
    order and accept only the exact release inputs, even on a second run.
    """
    hashes = {}
    for line in (ROOT / f'{name}{suffix}.sha256').read_text().splitlines():
        digest, path = line.split()
        hashes[path] = digest

    def matches(base):
        return all(hashlib.sha256((base / path).read_bytes()).hexdigest() == digest
                   for path, digest in hashes.items())

    def patch(stage, files, reverse=False):
        for file in files:
            args = ['patch', '-p1', '--quiet', '--force', '--fuzz=0', '-i', str(file)]
            if reverse:
                args.append('--reverse')
            if subprocess.run(args, cwd=stage, stdout=subprocess.PIPE).returncode:
                return False
        return True

    with tempfile.TemporaryDirectory(prefix='wed-') as tmp:
        stage = Path(tmp)
        for path in hashes:
            write(stage / path, (tree / path).read_bytes())
        if not matches(stage):
            # Try the optional series on its own copy, so a failed reverse
            # patch cannot leave a partially reverted source in the staging area.
            if optional:
                trial = stage / 'trial'
                for path in hashes:
                    write(trial / path, (stage / path).read_bytes())
                if patch(trial, reversed(optional), reverse=True):
                    stage = trial
            if not patch(stage, reversed(series), reverse=True) or not matches(stage):
                sys.exit(f'{tree}: expected pinned release inputs or this exact WED overlay')
        if not patch(stage, series) or (compact and not patch(stage, optional)):
            sys.exit(f'{tree}: cannot apply WED series')
        return {tree / path: (stage / path).read_bytes() for path in hashes}


def write(path, data):
    if not path.exists() or path.read_bytes() != data:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)


def kernel_patch_bytes(release):
    series = (ROOT / 'kernel.patch').read_bytes()
    if release == '25.12.6':
        return series
    if release != '25.12.7':
        raise ValueError(f'Unsupported OpenWrt release {release}')
    # Preserve the common WED ABI series; only FE probe ordering changed.
    header = b'--- a/drivers/net/ethernet/mediatek/mtk_eth_soc.c\n'
    if series.count(header) != 1:
        raise ValueError('expected one FE source diff')
    start = series.index(header)
    end = series.index(b'\n--- a/', start + len(header)) + 1
    return series[:start] + (ROOT / 'eth-25.12.7.patch').read_bytes() + series[end:]


def install(linux, ring, npkt, mt76, compact, release="25.12.6"):
    suffix = ".25.12.7" if release == "25.12.7" else ""
    src = linux / DRIVERS
    dest = src / 'wed_rs'
    regs = subprocess.check_output([sys.executable, ROOT / 'regs.py', src / 'mtk_wed_regs.h'])
    with tempfile.TemporaryDirectory(prefix='wed-series-') as tmp:
        patch = Path(tmp) / 'kernel.patch'
        patch.write_bytes(kernel_patch_bytes(release))
        changes = patched(linux, 'linux', [patch], suffix=suffix)
    if mt76:
        changes.update(patched(mt76, 'mt76', sorted((ROOT / 'mt76').glob('*.patch')),
                               sorted((ROOT / 'mt76/optional').glob('*.patch')), compact, suffix))
    for path, data in changes.items():
        write(path, data)
    for path in ROOT.glob('**/*'):
        rel = path.relative_to(ROOT)
        if 'tests' in rel.parts or 'mt76' in rel.parts:
            continue
        if path.suffix in ('.rs', '.h', '.c', '.mk', '.lds'):
            write(dest / rel, path.read_bytes())
    write(dest / 'regs.rs', regs)
    write(linux / 'include/linux/soc/mediatek/wed_profile.h', f'''/* SPDX-License-Identifier: GPL-2.0-only */
#define MTK_WED_ABI(name) name##_wed_rs_v2_{ring}_{npkt}_{int(compact)}
#define MTK_WED_AX3000T_RX_RING_SIZE {ring}
#define MTK_WED_AX3000T_RX_NPKT {npkt}
'''.encode())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--linux', type=Path)
    parser.add_argument('--print-kernel-patch', action='store_true')
    parser.add_argument('--ring', type=int, choices=(512, 1024, 1536), default=1536)
    parser.add_argument('--npkt', type=int, choices=(4096, 8192, 12288), default=12288)
    parser.add_argument('--mt76', type=Path)
    parser.add_argument('--compact', action='store_true')
    parser.add_argument('--release', choices=('25.12.6', '25.12.7'), default='25.12.6')
    args = parser.parse_args()
    if args.print_kernel_patch:
        sys.stdout.buffer.write(kernel_patch_bytes(args.release))
        return
    if not args.linux:
        parser.error('--linux is required for staging')
    if args.compact and not args.mt76:
        parser.error('--compact requires --mt76')
    install(args.linux, args.ring, args.npkt, args.mt76, args.compact, args.release)


if __name__ == '__main__':
    main()
