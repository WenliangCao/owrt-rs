#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Fail closed at the product boundary, not just at a kernel or crate build."""
import argparse
import csv
import hashlib
from pathlib import Path
import re

if not __debug__:
    raise SystemExit('package verification requires ordinary Python (no -O)')

OFFICIAL_ABI = '6.12.122~d8fec27422a1f85c9ef6749beff86102-r1'
EXTRA = {'ethtool', 'wpad-mbedtls', *('luci-i18n-'+n+'-zh-cn' for n in
         ('base','firewall','package-manager','attendedsysupgrade'))}


def read(root):
    records, owners = {}, {}
    for block in (root/'lib/apk/db/installed').read_text().strip().split('\n\n'):
        name = None
        current = None
        fields = {}
        for line in block.splitlines():
            key, _, value = line.partition(':')
            if key == 'P':
                name = value
            if key in ('P', 'V', 'A', 'D', 'p'):
                assert key not in fields
                fields[key] = value
            if key == 'F':
                current = value
            if key == 'R':
                assert name is not None and current is not None
                path = (current+'/'+value).lstrip('/')
                owners.setdefault(path, set()).add(name)
        assert name and name not in records
        records[name] = fields
    return records, owners


def verify(repo, root, kind):
    records, owners = read(root)
    # The release's official, public APK trust store must survive both the
    # source build and the offline ownership transfer exactly. A temporary
    # package signer never authorizes future updates on the target.
    keydir = root/'etc/apk/keys'
    assert not keydir.is_symlink() and keydir.is_dir()
    keys = list(keydir.iterdir())
    assert len(keys)==1 and keys[0].name=='openwrt-25.12.pem', keys
    assert keys[0].is_file() and not keys[0].is_symlink()
    assert hashlib.sha256(keys[0].read_bytes()).hexdigest()=='27d61d827d64ccf2f46dce5f52aec6279404d4a00686dafb22f52f3b4ee675f8'
    with (repo/'manifests/ax3000t-stock-openwrt-25.12.7/packages.tsv').open() as fp:
        stock = {r['package']:r['25.12.7'] for r in csv.DictReader(fp, delimiter='\t')}
    expected = set(stock)
    if kind != 'official':
        expected.remove('wpad-basic-mbedtls')
        expected.update(EXTRA)
    if kind == 'native':
        expected.add('owrt-control-plane')
    if set(records) != expected:
        raise ValueError(f'package set: missing={sorted(expected-records.keys())} extra={sorted(records.keys()-expected)}')
    release = (root/'etc/openwrt_release').read_text().splitlines()
    assert "DISTRIB_RELEASE='25.12.7'" in release and "DISTRIB_TARGET='mediatek/filogic'" in release
    assert "DISTRIB_REVISION='r33553-be3d18fc70'" in release
    kernel = records['kernel']['V']
    assert bool(re.fullmatch(r'6\.12\.122~[0-9a-f]{32}-r1', kernel))
    assert (kernel == OFFICIAL_ABI) == (kind == 'official')
    version_errors = [f'{n}: expected {stock[n]}, found {records[n]["V"]}' for n in
                      sorted((set(stock) & records.keys()) - {'kernel'}) if records[n]['V'] != stock[n]]
    if kind != 'official':
        assert records['wpad-mbedtls']['V'] == records['hostapd-common']['V']
        for name in EXTRA:
            if name.startswith('luci-i18n-'):
                assert records[name]['V'] == records['luci-base']['V']
    # Keep every original ABI/virtual name and constraint, not just versions
    # or the *number* of changed .7 dependency lists. Only the exact custom
    # kernel token can differ from the official installed package contract.
    with (repo/'manifests/ax3000t-stock-openwrt-25.12.7/package-contracts.tsv').open() as fp:
        contracts={r['package']:r for r in csv.DictReader(fp,delimiter='\t')}
    assert contracts.keys() == stock.keys()
    def contract(name, ref):
        r=records[name]
        want=set(ref['dependencies'].split())
        want={('kernel='+kernel) if d=='kernel='+OFFICIAL_ABI else d for d in want}
        got=set(r.get('D','').split())
        provides=set(ref['provides'].split())
        if name=='wpad-mbedtls':
            provides.discard('wpad-basic-mbedtls-any');provides.add('wpad-mbedtls-any')
        actual=set(r.get('p','').split())
        assert (r['A'],got,actual)==(ref['architecture'],want,provides),(name,got^want,actual^provides)
    for name in set(stock) & records.keys():
        contract(name,contracts[name])
    if kind!='official':
        contract('wpad-mbedtls',contracts['wpad-basic-mbedtls'])
        # The six profile extras must come from the pinned source set. Public
        # rolling .7 package mirrors need not remain on the image's feed SHA.
        assert records['ethtool']['V']=='6.15-r1'
        contract('ethtool',dict(architecture='aarch64_cortex-a53',dependencies='libc',provides='ethtool-any'))
        for name in EXTRA:
            if not name.startswith('luci-i18n-'): continue
            unit=name.removeprefix('luci-i18n-').removesuffix('-zh-cn')
            app='luci-base' if unit=='base' else 'luci-app-'+unit
            # Pinned luci.mk declares DEPENDS:=$(PKG_NAME) (unversioned);
            # apk also records its concrete -any virtual provider. Assert
            # equal *installed* versions separately, with the original ABI.
            assert records[name]['V']==records[app]['V'], (name,app)
            contract(name,dict(architecture='noarch',dependencies=f'libc {app}',provides=name+'-any'))
    if kind=='native':
        combined=records['owrt-control-plane']
        excluded={d for d in combined['D'].split() if d.startswith('!')}
        assert excluded=={'!owrt-'+n for n in ('fw4','httpd','logd','reload-config','rpcd','switch','ubusd','uci')}
        assert not {x[1:] for x in excluded} & records.keys()
        for d in set(combined['D'].split())-excluded:
            name,eq,version=d.partition('=')
            assert eq and records[name]['V']==version,(name,version)
    with (repo/'manifests/ax3000t-stock-openwrt-25.12.7/firmware.tsv').open() as fp:
        firmware = {r['installed_path']:r['new_sha256'] for r in csv.DictReader(fp, delimiter='\t')}
    actual = {str(f.relative_to(root)) for f in (root/'lib/firmware').rglob('*') if f.is_file()}
    assert actual == firmware.keys(), (actual ^ firmware.keys())
    for path, digest in firmware.items():
        assert hashlib.sha256((root/path).read_bytes()).hexdigest() == digest, path
    modules = []
    for path, packages in owners.items():
        if not path.endswith('.ko'):
            continue
        assert path.startswith('lib/modules/6.12.122/') and len(packages) == 1, (path,packages)
        package, = packages
        assert package.startswith('kmod-') and 'kernel='+kernel in records[package]['D'].split()
        assert (root/path).is_file()
        modules.append(path)
    files = {str(f.relative_to(root)) for f in (root/'lib/modules').rglob('*.ko')}
    assert files and files == set(modules)
    if kind != 'official':
        assert not any(OFFICIAL_ABI.split('~')[1].split('-')[0] in f.read_text()
                       for f in (root/'etc/apk/repositories.d').glob('*.list'))
    # Report all original version disagreements only after also checking the
    # independently useful contracts and module/firmware invariants. No
    # success receipt is emitted for an invalid source or native product.
    if version_errors:
        raise ValueError('published version mismatches: '+', '.join(version_errors))
    print(f'{kind}: {len(records)} packages, {len(set(stock) & records.keys())} original dependency/provides contracts, {len(modules)} uniquely owned modules, {len(firmware)} firmware/regulatory files, kernel={kernel}')


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('kind', choices=('official','source','native')); p.add_argument('root',type=Path)
    p.add_argument('--repo', type=Path, default=Path(__file__).resolve().parents[3])
    a = p.parse_args()
    verify(a.repo, a.root, a.kind)
