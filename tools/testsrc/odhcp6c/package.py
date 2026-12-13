#!/usr/bin/env python3
"""Stage one local APK in a throwaway user-mode package DB and test rollback.

This deliberately does not chroot, run package scripts, invoke networking or
modify an existing installation. No root privileges required. Use only a
verified v0.4.1 rootfs and an APK freshly built from this tree.
"""
import argparse
import hashlib
import lzma
import os
from pathlib import Path
import shlex
import shutil
import stat
import subprocess as sp
import tempfile

from verify import check, digest, matching, run

CLIENT = 'usr/sbin/odhcp6c'
BACKUP = 'usr/libexec/owrt-odhcp6c/stock'
CANDIDATE = 'usr/libexec/owrt-odhcp6c/native'
SELECTOR = 'usr/sbin/owrt-select-odhcp6c'
HOOK = 'lib/netifd/dhcpv6.script'
PROTOCOL = 'lib/netifd/proto/dhcpv6.sh'
STOCK = 'efab1718a2b4038d1e2d9b150bec9c8ebc9df29d4af423e956a24530e06893f2'


def install(stock, root, package):
    for name in ['etc/apk/arch', 'etc/apk/world', CLIENT, HOOK, PROTOCOL]:
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(stock / name, path)
        path.chmod(stat.S_IMODE((stock / name).stat().st_mode))
    shutil.copytree(stock / 'lib/apk/db', root / 'lib/apk/db')
    host = Path(os.environ.get('STAGING_DIR_HOST', Path(os.environ['SDK']) / 'host'))
    apk = host / 'bin/apk'
    metadata = run([apk, 'adbdump', package]).decode()
    check(metadata.count('user: root') == metadata.count('group: root') == metadata.count('mode: '),
          'not root-owned')
    check('odhcp6c=2026.06.27~10a52220-r3' in metadata and 'replaces:' not in metadata,
          'wrong pin or package replacement')
    options = [apk, '--root', root, '--arch', 'aarch64_cortex-a53', '--no-network',
               '--no-cache']
    # Package is local and unsigned; only this newly-created scratch DB is in scope.
    run([*options, '--usermode', '--initdb', '--allow-untrusted', '--no-scripts',
         '--no-logfile', '--sync=no', 'add', package])
    for name in [CANDIDATE, SELECTOR, BACKUP]:
        check(b'owrt-native-odhcp6c-0.1.0-r1' in run([*options, 'info', '--who-owns', '/'+name]),
              'unexpected owner')
        file = root / name
        check(not file.is_symlink() and stat.S_IMODE(file.stat().st_mode) == 0o755, 'wrong mode')
    for name in [HOOK, PROTOCOL]:
        check((stock / name).read_bytes() == (root / name).read_bytes(), 'callback or protocol overwritten')
        check(b'owned by odhcp6c-2026' in run([*options, 'info', '--who-owns', '/'+name]), 'script owner')
    check(b'owned by odhcp6c-2026' in run([*options, 'info', '--who-owns', '/'+CLIENT]), 'client owner')
    matching((stock / CLIENT).read_bytes(), (root / CLIENT).read_bytes())
    print('APK metadata / user-mode install / owner / script checks: OK')
    return options


def verify(stock, root):
    qemu = [os.environ['CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER'], '-L', stock,
            '-E', f'LD_LIBRARY_PATH={stock}/lib:{stock}/usr/lib']
    client, backup = root / CLIENT, root / BACKUP
    original = backup.read_bytes()
    staged = root / CANDIDATE
    native = staged.read_bytes()
    check(digest(original) == STOCK and native != original, 'wrong original')
    for name, data in [('original', original), ('candidate', native)]:
        print(f'{name} ELF={len(data)} XZ6={len(lzma.compress(data, preset=6))} sha256={digest(data)}')

    def help_text(path):
        result = sp.run([*qemu, path, '-h'], capture_output=True)
        check(result.returncode == 1 and not result.stdout and len(result.stderr) == 1691, 'help')
        return result.stderr

    reference = help_text(backup)
    matching(reference, help_text(staged))
    # Only the three path declarations in the installed script change.
    # Host scripts have no extra prefix. For ash, adapt nested executable
    # dispatch to QEMU explicitly; there is no binfmt dependency.
    script = (root / SELECTOR).read_text()
    for var, name in [('client', CLIENT), ('copy', BACKUP), ('candidate', CANDIDATE)]:
        old = f'{var}=/{name}\n'
        check(script.count(old) == 1, 'script declaration drift')
        script = script.replace(old, var + '=' + shlex.quote(str(root/name)) + '\n')
    busybox = stock / 'bin/busybox'
    applets = []
    for name in ['bin/mktemp', 'bin/cp', 'bin/chmod', 'bin/mv', 'bin/rm', 'usr/bin/sha256sum']:
        path = stock / name
        check(path.resolve(strict=True) == busybox, 'unexpected release provider: ' + name)
        dispatch = shlex.join(map(str, [*qemu, busybox, path.name]))
        applets.append(path.name + '() { ' + dispatch + ' "$@"; }\n')
    for command, prefix in [(['/bin/sh'], ''), ([*qemu, busybox, 'ash'], ''.join(applets))]:
        def select(mode, status=0, fault=''):
            test = (prefix + fault + script).encode()
            p = sp.run([*command, '-s', mode], input=test, capture_output=True, timeout=60)
            check(p.returncode == status, f'select status {p.returncode}: {p.stderr!r}')
            check(not list(client.parent.glob('odhcp6c.??????')), 'leftover staging file')

        previous = client.stat().st_ino
        select('invalid', 2)
        staged.write_bytes(b'wrong image')
        select('native', 1)
        matching(original, client.read_bytes())
        staged.write_bytes(native)
        for applet in ['cp', 'mv']:
            select('native', 7, applet + '() { return 7; }\n')
            matching(original, client.read_bytes())
            check(client.stat().st_ino == previous, 'partially switched on ' + applet + ' failure')
        select('native')
        check(client.stat().st_ino != previous, 'not activated')
        matching(native, client.read_bytes())
        matching(reference, help_text(client))
        previous = client.stat().st_ino
        select('native')
        check(client.stat().st_ino == previous, 'activation idempotence')
        backup.write_bytes(b'wrong image')
        select('stock', 1)
        matching(native, client.read_bytes())
        backup.write_bytes(original)
        client.write_bytes(b'unrelated')
        select('stock', 1)
        check(client.read_bytes() == b'unrelated', 'overwrote unrelated client')
        client.unlink()
        client.symlink_to(backup)
        select('stock', 1)
        check(client.is_symlink() and backup.read_bytes() == original, 'followed a symlink')
        client.unlink()
        client.write_bytes(native)
        client.chmod(0o755)
        previous = client.stat().st_ino
        select('stock')
        check(client.stat().st_ino != previous, 'not replaced')
        matching(original, client.read_bytes())
        previous = client.stat().st_ino
        select('stock')
        check(client.stat().st_ino == previous, 'idempotence')
        matching(reference, help_text(client))
        print(f'{command[-1]}: 5 refusals, 2 staging failures, activation, recovery, idempotence, restored CLI: OK')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('stock', type=Path)
    parser.add_argument('package', type=Path)
    args = parser.parse_args()
    stock, package = args.stock.resolve(), args.package.resolve()
    check(digest((stock / CLIENT).read_bytes()) == STOCK, 'wrong C binary')
    print(f'APK bytes={package.stat().st_size} sha256={hashlib.sha256(package.read_bytes()).hexdigest()}')
    # apk rejects ephemeral tmpfs-backed system roots by default.
    with tempfile.TemporaryDirectory(dir=package.parent, prefix='test-') as tmp:
        root = Path(tmp)
        options = install(stock, root, package)
        verify(stock, root)
        run([*options, '--no-scripts', '--no-logfile', '--sync=no', 'del', 'owrt-native-odhcp6c'])
        for name in [CLIENT, HOOK, PROTOCOL]:
            matching((stock / name).read_bytes(), (root / name).read_bytes())
            check(b'owned by odhcp6c-2026' in run([*options, 'info', '--who-owns', '/'+name]), 'owner lost')
        check(not any((root / name).exists() for name in [CANDIDATE, SELECTOR, BACKUP]), 'staged files retained')
        print('Post-recovery removal keeps the complete original entry point and hooks: OK')


if __name__ == '__main__':
    main()
