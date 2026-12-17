#!/usr/bin/env python3
"""Exercise only upgrade extraction and S95 on disposable virtual UBI volumes."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import guest

HERE = Path(__file__).resolve().parent
PATCH = HERE.parents[1] / 'packaging/base-files/100-ax3000t-restore.patch'
SCRIPTS = ('lib/preinit/80_mount_root', 'etc/init.d/done')
STOCK = {
    SCRIPTS[0]: 'da58cd08d9de0f9fd51fa2591314a1f32d9f8fadd6e7047a2dc716a87f3857cf',
    SCRIPTS[1]: '5e1a170f7855f5294fb2c026301d7165695a081dca095780a0b898319c6b6252',
    'bin/busybox': 'aeeda86015e809106a5d247fd8504ac45e01bde0711f4d80af60fc2885ee923a',
    'sbin/mount_root': 'cfd8e3104617f9e75195d4b820e2f4162344c123af3029417bd1c29c08210c8e',
    'lib/libfstools.so': 'bd437ba9883c01571a59985f5a4d96a513f04f6b7f14dc7087a310924133e7eb',
    'etc/rc.common': 'dd8ae95c78d10cccf78cb487874f163ace4c1ee14dace05fe28393b19ba639e4',
    'lib/functions.sh': '9517db82e694624559c41f3773f3f18bf5d3cd1b0ffc41bfb514fa2c08d08062',
    'lib/functions/preinit.sh': '1ccf53d231d142072efdb38935874b0785b2114cbf000c7b57e48a620857a225',
    'lib/functions/service.sh': 'afb750abd9c4b4eeb1e8dc5eb9f66c7d47774782494f2c168183390803db3b91',
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=('stock', 'fixed'))
    parser.add_argument('--fstools', type=Path)
    args = parser.parse_args()
    if os.geteuid() == 0:
        parser.error('run as an unprivileged user')
    root = guest.STOCK
    for name, expected in STOCK.items():
        if guest.digest(root / name) != expected:
            raise ValueError(f'unexpected release file: {name}')
    with tempfile.TemporaryDirectory() as folder:
        work = Path(folder)
        files = {name: root / name for name in ('lib/functions/preinit.sh', 'etc/rc.common',
                                                 'lib/functions/service.sh')}
        stages = work / 'package/base-files/files'
        for name in SCRIPTS:
            (stages / name).parent.mkdir(parents=True)
            shutil.copy(root / name, stages / name)
        if args.mode == 'fixed':
            helper = 'lib/functions/owrt-restore.sh'
            (stages / helper).parent.mkdir()
            subprocess.run(['patch', '--batch', '-p1', '--fuzz=0', '-i', PATCH], cwd=work, check=True)
            files[helper] = stages / helper
        marker = work / args.mode
        marker.touch()
        files['etc/restore-' + args.mode] = marker
        rom = guest.make_root(work, args.fstools, files, entry=HERE / 'guest-restore.sh',
                              restore_scripts=stages)
        (work / 'ramdisk').write_bytes(guest.initramfs(rom))
        kind = 'rust' if args.fstools else 'c'
        print(args.mode, kind, guest.digest(args.fstools or root / 'sbin/mount_root'), flush=True)
        if args.mode == 'fixed':
            # This is a separate fresh volume. Stop only our own QEMU process.
            cut = work / 'cut'
            cut.mkdir()
            shutil.copyfile(work / 'ramdisk', cut / 'ramdisk')
            guest.boot(cut, 'first', kind, 'restore-before-done')
            source, = (line.split(b':')[-1] for line in (cut / 'log').read_bytes().splitlines()
                       if line.startswith(b'FS:source:'))
            recovered = guest.boot(cut, 'restore-recover', kind)
            if len(source) != 64 or 'FS:retained:' + source.decode('ascii') not in recovered:
                raise RuntimeError('archive changed after interrupted preinit')
        for phase in ('first', 'restore-next', 'restore-ram'):
            guest.boot(work, phase, kind)


if __name__ == '__main__':
    main()
