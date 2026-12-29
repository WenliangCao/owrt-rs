#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Pack (never execute/install) real LuCI-owned payloads using apk-tools 3.
Use: python3 luci-packing.py SDK_HOST_APK ROOT_A ROOT_B NEW_WORKDIR
Both roots can come from independent builds. mkpkg metadata is taken from each
installed DB; only the retained original maintainer script inputs are replayed.
These controls establish a timestamp effect, not a byte match to the original
source producer. The clean whole-firmware build remains independently required.
"""
import argparse
import os
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import tarfile

NAMES = ['luci-'+s for s in (
    'app-attendedsysupgrade app-firewall app-package-manager base '
    'i18n-attendedsysupgrade-zh-cn i18n-base-zh-cn i18n-firewall-zh-cn '
    'i18n-package-manager-zh-cn lib-uqr mod-network mod-status mod-system '
    'proto-ipv6 proto-ppp theme-bootstrap').split()]
FIELDS = dict(A='arch', V='version', T='description', L='license', D='depends',
              U='url', m='maintainer', p='provides', o='origin')
PACKAGE_EPOCH = 1797530777
HERE = Path(__file__).resolve().parents[1] / '25.12.7'


def stage(root, directory):
    records, owners = runpy.run_path(str(HERE/'verify-root.py'))['read'](root)
    db = {}
    for block in (root/'lib/apk/db/installed').read_text().strip().split('\n\n'):
        header = {line[0]: line[2:] for line in block.splitlines() if line[0] in {*FIELDS, 'P'}}
        db[header['P']] = header
    result = {}
    with tarfile.open(root/'lib/apk/db/scripts.tar.gz') as tar:
        members = tar.getmembers()
        for name in NAMES:
            d = directory/name
            idir = d/name
            scripts = d/'scripts'
            scripts.mkdir(parents=True)
            args = ['mkpkg', '--info', 'name:'+name]
            for key, field in FIELDS.items():
                if key in db[name]:
                    args.extend(['--info', field+':'+db[name][key]])
            pattern = re.compile(re.escape(name+'-'+records[name]['V']) +
                                 r'\.X1[0-9a-f]{40}\.(post-upgrade|pre-deinstall|post-install|post-deinstall|pre-install|pre-upgrade)')
            for member in members:
                match = pattern.fullmatch(member.name)
                if match is None:
                    continue
                if not member.isfile():
                    raise ValueError(f'not a regular public script: {member.name}')
                dst = scripts/match[1]
                dst.write_bytes(tar.extractfile(member).read())
                args.extend(['--script', match[1]+':'+str(dst)])
            count = 0
            for rel, origin in owners.items():
                if name not in origin:
                    continue
                if Path(rel).is_absolute() or '..' in Path(rel).parts:
                    raise ValueError(f'invalid relative path: {rel}')
                dst = idir/rel
                src = root/rel
                dst.parent.mkdir(parents=True, exist_ok=True)
                if src.is_symlink():
                    dst.symlink_to(os.readlink(src))
                elif src.is_file():
                    shutil.copy2(src, dst)
                else:
                    raise ValueError(f'not a regular package entry: {rel}')
                count += 1
            if count == 0:
                raise ValueError(f'no installed payload: {name}')
            result[name] = idir, args+['--files', str(idir)], count
    return result


def pack(apk, unit, epoch, mtime, label):
    idir, args, _ = unit
    for f in [*idir.rglob('*'), idir]:
        os.utime(f, (mtime, mtime), follow_symlinks=False)
    producer = [str(apk)]
    out = idir.parent/(label+'.apk')
    subprocess.run([*producer, *args, '--output', str(out)],
                   env=dict(os.environ, SOURCE_DATE_EPOCH=str(epoch), LC_ALL='C', TZ='UTC'),
                   check=True, stdout=subprocess.DEVNULL)
    return out.read_bytes()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--epoch', type=int, default=PACKAGE_EPOCH, help='real pinned LuCI release epoch')
    for name in ('apk', 'root_a', 'root_b', 'work'):
        parser.add_argument(name, type=Path)
    opt = parser.parse_args()
    apk = opt.apk.resolve()
    opt.work.mkdir(exist_ok=False)
    sides = [stage(root.resolve(), opt.work.resolve()/tag)
             for root, tag in [(opt.root_a, 'a'), (opt.root_b, 'b')]]
    if opt.epoch != PACKAGE_EPOCH:
        raise ValueError('unexpected pinned source epoch')
    print('package\towned_paths\tfixed_input_stock\tmtime_only_stock\tepoch_only_stock\tfixed_release_epoch')
    for name in NAMES:
        outcomes = []
        for label, env_delta, time_delta in [
                ('identical', 0, 0), ('file-time', 0, 6000),
                ('epoch-only', 6000, 0), ('release-epoch', 0, 100000)]:
            artifacts = [pack(apk, side[name], opt.epoch + i*env_delta,
                              opt.epoch-12000 + i*time_delta, label)
                         for i, side in enumerate(sides)]
            outcomes.append(artifacts[0] == artifacts[1])
        print(name, sides[0][name][2], *outcomes, sep='\t')
        if outcomes != [True, True, False, True]:
            raise ValueError(f'{name}: independent payload or clock counterexample {outcomes}')
    print('15/15 same-input, mtime-only, epoch-only and pinned-feed epoch comparisons')


if __name__ == '__main__':
    main()
