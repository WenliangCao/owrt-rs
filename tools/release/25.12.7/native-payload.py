#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Produce a complete, package-owned root overlay. Never write into a live root."""
import hashlib
import json
import os
from pathlib import Path
import posixpath
import shutil
import stat
import subprocess
import sys
import runpy

if not __debug__:
    raise SystemExit('package verification requires ordinary Python (no -O)')

repo, root, elfs, work = map(lambda x: Path(x).resolve(), sys.argv[1:])
# 'root' is the read-only, freshly unpacked *candidate* sysupgrade filesystem.
# Never apply the old release as an overlay and never borrow .6 fallbacks.
read = runpy.run_path(str(Path(__file__).with_name('verify-root.py')))['read']
packages, owners = read(root)
out = work/'payload'; out.mkdir(mode=0o755)
elfs = elfs/'elf'
stock = 'usr/libexec/owrt-stock/'
preview = 'usr/libexec/owrt-stock-preview/'
ledger = {}


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def dst(path):
    assert not path.startswith('/') and '..' not in path.split('/')
    p = out/path
    p.parent.mkdir(parents=True, exist_ok=True)
    if p.is_symlink() or p.is_file():
        p.unlink()
    return p


def copy(source, path, mode=None):
    if not source.is_file() or source.is_symlink():
        raise ValueError(f'not an ordinary input: {source}')
    p = dst(path); shutil.copyfile(source, p)
    p.chmod(stat.S_IMODE(source.stat().st_mode) if mode is None else mode)
    return p


def original(path):
    # Absolute symlinks in a firmware payload are root-relative, never host
    # paths. Resolve the product's applet links explicitly and bound cycles.
    name = path
    for _ in range(24):
        p = root/name
        if not p.parent.resolve().is_relative_to(root):
            raise ValueError(f'parent escapes root: {name}')
        if not p.is_symlink():
            return p
        target = os.readlink(p)
        name = posixpath.normpath(target if target.startswith('/')
                                  else '/'+posixpath.dirname(name)+'/'+target).lstrip('/')
    raise ValueError(f'applet link cycle: {path}')


def backup(path, group=stock):
    if path in ledger:
        return
    src = original(path); copy(src, group+path)
    ledger[path] = {'stock_owner': sorted(owners.get(path, set())),
                    'stock_sha256': sha(src), 'copy': '/'+group+path}


def link(old, new):
    os.link(out/old, dst(new))


def symlink(value, new):
    dst(new).symlink_to(value)


def elf(name, path):
    prog = elfs/name
    header = prog.read_bytes()[:20]
    assert header[:6] == b'\x7fELF\x02\x01' and header[18:20] == b'\xb7\x00', name
    copy(prog, path, 0o755)


for name in ['init-overlay','luci-overlay']:
    subprocess.run(['cp','-a',str(work/name)+'/.',str(out)],check=True)
out.chmod(0o755)

# Validate artifacts against programs.sh, including the separately trained
# dnsmasq; directory names do not prove that two binaries share a checkout.
build_rows = (elfs.parent/'build.txt').read_text().splitlines()
recorded = {}
for line in build_rows[1:]:
    digest, name, *_ = line.split()
    if name in recorded or not (elfs/name).is_file() or sha(elfs/name) != digest:
        raise ValueError(f'program receipt mismatch: {name}')
    recorded[name] = digest
if set(recorded) != {p.name for p in elfs.iterdir() if p.is_file()}:
    raise ValueError('incomplete program receipt')

core = {
    'dnsmasq-rs':'usr/sbin/dnsmasq', 'fw4-rs':'sbin/fw4', 'httpd-rs':'usr/sbin/uhttpd',
    'logd-rs':'sbin/logd', 'netifd-rs':'sbin/netifd', 'procd-rs':'sbin/procd',
    'reload-config-rs':'sbin/reload_config', 'uci-rs':'sbin/uci', 'ubusd-rs':'sbin/ubusd',
    'odhcpd-rs':'usr/sbin/odhcpd', 'rpcd-rs':'sbin/rpcd'}
for name,path in core.items():
    backup(path); elf(name,path)
for name,path in [('udhcpc-rs','sbin/udhcpc'),('odhcp6c-rs','usr/sbin/odhcp6c'),
                  ('entropy-rs','sbin/urngd'),('ujail-rs','sbin/ujail'),
                  ('uclient-fetch','bin/uclient-fetch'),('fwtool','usr/bin/fwtool')]:
    backup(path,preview); elf(name,path)
for old,new in [('sbin/uci','sbin/validate_data'),('sbin/uci','sbin/kmodloader'),
                ('sbin/urngd','sbin/urandom_seed'),('sbin/urngd','usr/bin/getrandom'),
                ('usr/sbin/uhttpd','usr/libexec/cgi-io')]:
    backup(new,preview); link(old,new)
for path in ('sbin/mount_root','sbin/factoryreset','sbin/jffs2mark','sbin/jffs2reset'):
    backup(path)
elf('fstools-rs','sbin/mount_root'); link('sbin/mount_root','sbin/factoryreset')
elf('system-rs','usr/libexec/system-rs')
for path in ('bin/ipcalc.sh','lib/netifd/dhcp-get-server.sh','sbin/ifstatus','sbin/devstatus','sbin/ifup'):
    symlink('/usr/libexec/system-rs',path)
for path,arg in [('lib/netifd/dhcp.script','--wan-event'),('lib/netifd/dhcpv6.script','--wan-event'),('sbin/wifi','--wifi')]:
    backup(path)
    lines = original(path).read_bytes().split(b'\n',1)
    if len(lines)!=2 or not lines[0].startswith(b'#!'):
        raise ValueError(path)
    p=dst(path); p.write_bytes(b'#!/sbin/netifd '+arg.encode()+b'\n'+lines[1]); p.chmod(0o755)
image = repo/'packaging/image'
for name,target,mode in [
    ('owrt-s4.init','etc/init.d/owrt-s4',0o755),('owrt-s4.conf','etc/owrt-s4.conf',0o644),
    ('07-owrt-s4','etc/uci-defaults/07-owrt-s4',0o755),
    ('owrt-dnsmasq-resilience.conf','etc/owrt-dnsmasq-resilience.conf',0o644),
    ('08-owrt-dnsmasq-resilience','etc/uci-defaults/08-owrt-dnsmasq-resilience',0o755),
    ('mt7981b-datapath-tune.init','etc/init.d/mt7981b-datapath-tune',0o755),
    ('50-mt7981b-datapath-tune.hotplug','etc/hotplug.d/net/50-mt7981b-datapath-tune',0o644),
    ('owrt-mt7981b.keep','lib/upgrade/keep.d/owrt-mt7981b',0o644)]:
    copy(image/'mt7981b'/name,target,mode)
for name, service in [('S98owrt-s4','owrt-s4'),('K10owrt-s4','owrt-s4'),
                      ('S99mt7981b-datapath-tune','mt7981b-datapath-tune'),('K10mt7981b-datapath-tune','mt7981b-datapath-tune')]:
    symlink('../init.d/'+service, 'etc/rc.d/'+name)
copy(image/'owrt-recover-c','usr/sbin/owrt-recover-c',0o755)
copy(image/'05-owrt-native','etc/uci-defaults/05-owrt-native',0o755)
copy(image/'owrt-log-settings.keep','lib/upgrade/keep.d/owrt-log-settings',0o644)
dst('lib/upgrade/keep.d/owrt-control-plane').write_text('/etc/owrt-control-plane-layout\n')
copy(repo/'packaging/openwrt/owrt-rpcd/files/owrt-rpcd-compat.json','usr/share/rpcd/acl.d/owrt-rpcd-compat.json',0o644)
# The source package still owns its config, helpers and library dependencies.
# Port only the two known integration files and feed the ABI-aware init stage.
backup('etc/init.d/dnsmasq'); backup('usr/share/acl.d/dnsmasq_acl.json')
copy(repo/'packaging/openwrt/owrt-dnsmasq/files/dnsmasq_acl.json','usr/share/acl.d/dnsmasq_acl.json',0o644)
# Only the kernel feed is inapplicable: the custom ABI is not published by
# upstream. Preserve every official userspace feed and signer unchanged.
repos = 'etc/apk/repositories.d/distfeeds.list'
lines = (root/repos).read_text().splitlines(keepends=True)
kernel_feeds = [l for l in lines if '/kmods/' in l]
if len(kernel_feeds) != 1 or '/25.12.7/' not in kernel_feeds[0]:
    raise ValueError(f'unexpected release feeds: {kernel_feeds}')
dst(repos).write_text(''.join(l for l in lines if l not in kernel_feeds))
# The native-full layout explicitly refuses in-place C rollback. Preserve
# original binaries for offline inspection, not a promise of safe live rollback.
build = (elfs.parent/'build.txt').read_text().splitlines()
meta = {'layout':'native-full','openwrt':'25.12.7','source_commit':build[0],
        'version':'25.12.7-r1','recovery':'separate sysupgrade; no in-place C rollback',
        'stock_files':ledger}
dst('usr/share/owrt-control-plane/release.json').write_text(json.dumps(meta,sort_keys=True,indent=2)+'\n')
paths = sorted(str(p.relative_to(out)) for p in out.rglob('*') if p.is_symlink() or p.is_file())
lst='lib/apk/packages/owrt-control-plane.list'
dst(lst).write_text(''.join('/'+path+'\n' for path in sorted([*paths,lst])))
native_owners = {n for path in paths for n in owners.get(path,())}
assert native_owners and not any(n=='kernel' or n.startswith('kmod-') for n in native_owners)
(work/'owners.json').write_text(json.dumps({n:packages[n]['V'] for n in sorted(native_owners)},sort_keys=True)+'\n')
print(f'{len(paths)+1} paths; {len(native_owners)} prior stock owners; {len(ledger)} .7 originals')
