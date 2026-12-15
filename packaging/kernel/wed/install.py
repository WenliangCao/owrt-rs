#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Install into disposable, OpenWrt-patched Linux and mt76 source trees."""
import argparse
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parent
DRIVERS = 'drivers/net/ethernet/mediatek'


def apply(tree, patch):
    args = ['patch', '-p1', '--batch', '--fuzz=0', '-i', str(patch)]
    if subprocess.run(args + ['--dry-run', '-R', '-f'], cwd=tree,
                      stdout=subprocess.DEVNULL).returncode == 0:
        return
    subprocess.run(args + ['--dry-run', '--forward'], cwd=tree, check=True)
    subprocess.run(args + ['--forward'], cwd=tree, check=True)


def write(path, data):
    if not path.exists() or path.read_bytes() != data:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)


def install(linux, ring, npkt):
    src = linux / DRIVERS
    dest = src / 'wed_rs'
    regs = subprocess.check_output([sys.executable, ROOT / 'regs.py', src / 'mtk_wed_regs.h'])
    apply(linux, ROOT / 'kernel.patch')
    for path in ROOT.glob('**/*'):
        rel = path.relative_to(ROOT)
        if 'tests' in rel.parts or 'mt76' in rel.parts:
            continue
        if path.suffix in ('.rs', '.h', '.c', '.mk', '.lds'):
            write(dest / rel, path.read_bytes())
    write(dest / 'regs.rs', regs)
    write(linux / 'include/linux/soc/mediatek/wed_profile.h', f'''/* SPDX-License-Identifier: GPL-2.0-only */
#define MTK_WED_AX3000T_RX_RING_SIZE {ring}
#define MTK_WED_AX3000T_RX_NPKT {npkt}
'''.encode())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--linux', type=Path, required=True)
    parser.add_argument('--ring', type=int, choices=(512, 1024, 1536), default=1536)
    parser.add_argument('--npkt', type=int, choices=(4096, 8192, 12288), default=12288)
    parser.add_argument('--mt76', type=Path)
    parser.add_argument('--compact', action='store_true')
    args = parser.parse_args()
    if args.compact and not args.mt76:
        parser.error('--compact requires --mt76')
    install(args.linux, args.ring, args.npkt)
    if args.mt76:
        for patch in sorted((ROOT / 'mt76').glob('*.patch')):
            apply(args.mt76, patch)
        if args.compact:
            for patch in sorted((ROOT / 'mt76/optional').glob('*.patch')):
                apply(args.mt76, patch)


if __name__ == '__main__':
    main()
