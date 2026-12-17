#!/usr/bin/env python3
"""Exercise both configuration paths on a disposable OpenWrt ARM64 guest."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import stat
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PINS = {
    'bin/busybox': 'aeeda86015e809106a5d247fd8504ac45e01bde0711f4d80af60fc2885ee923a',
    'sbin/validate_data': '026625910cd85bf4e286a8374844b7262a5d95a67e7e7d05acf4cb2efa6a993b',
    'bin/ubus': '9bc20e73e500c724e0ad8132b894e7dba7ca49a41cd20c38dd0b9fa23f9412eb',
    'etc/init.d/system': '794d5e58fead1111cdc9d9a48854a92427a81c7baf514900c5be99c2d522e445',
    'etc/rc.common': 'dd8ae95c78d10cccf78cb487874f163ace4c1ee14dace05fe28393b19ba639e4',
    'lib/functions/procd.sh': '496d6c5246390db3c514ca1dc9c34305f5806fb59cc627127072617ffd0719e1',
}
KERNEL = '2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0'


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def image(args):
    guest = runpy.run_path(str(ROOT / 'tools/ujail/lab.py'))['Archive']()
    spec = json.loads((ROOT / 'packaging/image/native-25.12.6.json').read_text())
    for name in ('ubusd', 'procd', 'uci', 'rpcd', 'reload-config'):
        item = spec['components'][name]
        path = item['path'].lstrip('/')
        binary = args.release / 'usr/libexec/owrt-stock' / path
        if digest(binary) != item['stock_sha256']:
            raise ValueError(path)
        if name == 'rpcd' and args.rpcd:
            binary = args.rpcd
        if name == 'reload-config' and args.reload:
            binary = args.reload
        if name in ('uci', 'ubusd', 'procd') and args.peers:
            binary = args.peers / name / 'target/aarch64-unknown-linux-musl/release' / (name + '-rs')
        print(path, digest(binary), flush=True)
        guest.put(path, binary)
    for path, expected in PINS.items():
        if digest(args.release / path) != expected:
            raise ValueError(path)
        guest.put(path, args.release / path)
    for path in ('proc', 'sys', 'tmp', 'run', 'var/run', 'etc/config'):
        guest.add(path, stat.S_IFDIR | 0o755)
    for name, dev in [('console', (5, 1)), ('null', (1, 3)), ('zero', (1, 5)),
                      ('urandom', (1, 9)), ('random', (1, 8)), ('kmsg', (1, 11))]:
        guest.add('dev/' + name, stat.S_IFCHR | 0o600, dev=dev)
    for pattern in ('lib/*.so*', 'usr/lib/*.so*', 'etc/passwd', 'etc/group', 'usr/bin/jsonfilter',
                    'usr/bin/jshn', 'usr/share/libubox/jshn.sh', 'lib/functions.sh',
                    'lib/functions/*.sh', 'lib/config/uci.sh', 'etc/init.d/rpcd',
                    'etc/rc.d/S10system', 'etc/rc.d/S12rpcd', 'usr/bin/getrandom',
                    'usr/share/acl.d/*.json', 'usr/share/rpcd/acl.d/*.json'):
        for source in sorted(args.release.glob(pattern)):
            path = str(source.relative_to(args.release))
            if source.is_symlink():
                guest.put(path, source)
            else:
                guest.add(path, source.stat().st_mode, source.read_bytes())
    for directory in ('bin', 'sbin', 'usr/bin', 'usr/sbin'):
        for source in (args.release / directory).iterdir():
            if source.is_symlink() and Path(os.readlink(source)).name == 'busybox':
                guest.put(str(source.relative_to(args.release)), source)
    guest.add('etc/config/rpcd', stat.S_IFREG | 0o600, b'config rpcd\n')
    guest.add('etc/owrt-config-lab', stat.S_IFREG | 0o400)
    guest.add('record', stat.S_IFREG | 0o755, b'#!/bin/sh\necho "$1" >>/tmp/notices\n')
    guest.put('init', HERE / 'guest.sh')
    guest.add('TRAILER!!!', 0)
    return guest.data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('release', type=Path, help='extracted v0.4.1 root')
    parser.add_argument('kernel', type=Path, help='OpenWrt 25.12.6 armsr/armv8 generic kernel')
    parser.add_argument('--rpcd', type=Path)
    parser.add_argument('--reload', type=Path)
    parser.add_argument('--peers', type=Path, help='components directory with musl release uci, ubusd and procd')
    args = parser.parse_args()
    if os.geteuid() == 0 or digest(args.kernel) != KERNEL:
        raise SystemExit('needs an unprivileged host and the pinned kernel')
    with tempfile.TemporaryDirectory() as tmp:
        initrd = Path(tmp) / 'initrd'
        initrd.write_bytes(image(args))
        out = subprocess.run(['qemu-system-aarch64', '-machine', 'virt', '-cpu', 'cortex-a53',
                              '-m', '256', '-accel', 'tcg', '-nodefaults', '-display', 'none',
                              '-monitor', 'none', '-serial', 'stdio', '-nic', 'none', '-no-reboot',
                              '-kernel', args.kernel, '-initrd', initrd, '-append',
                              'console=ttyAMA0 rdinit=/init quiet panic=1 owrt_config_lab=1'],
                             stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, timeout=75, check=True)
        lines = out.stdout.decode(errors='replace').splitlines()
        for line in lines:
            print(line)
        if ('HANDOFF exit=0' not in lines
                or 'HANDOFF recovered kernel=Cirrus draft=Drift system-events=7' not in lines
                or any('wrong permissions' in line for line in lines)):
            raise SystemExit('configuration handoff did not converge')


if __name__ == '__main__':
    main()
