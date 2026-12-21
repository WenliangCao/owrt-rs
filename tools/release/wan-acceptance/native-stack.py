#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Install the exact candidate WAN subset in a disposable .7 userspace control.
Never the full firmware: the kernel, remaining packages, DNS peer and other
services are specified separately. Emit actual binary and callback hashes.
"""
from pathlib import Path
import hashlib
import json
import os
import shutil
import sys
root,bins=map(lambda s:Path(s).resolve(),sys.argv[1:]);assert os.geteuid()==0
assert root.name=='control-root' and (root/'etc/openwrt_release').is_file() and "'25.12.7'" in (root/'etc/openwrt_release').read_text()
receipts={}
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def dest(rel):
    p=root/rel
    if not p.parent.resolve().is_relative_to(root):raise ValueError(('parent escapes scratch root',rel))
    p.parent.mkdir(parents=True,exist_ok=True);p.unlink(missing_ok=True);return p
for binary,rel in [('netifd-rs','sbin/netifd'),('ubusd-rs','sbin/ubusd'),('uci-rs','sbin/uci'),('udhcpc-rs','sbin/udhcpc'),
                   ('odhcp6c-rs','usr/sbin/odhcp6c'),('fw4-rs','sbin/fw4'),('system-rs','usr/libexec/system-rs'),
                   ('httpd-rs','usr/sbin/uhttpd'),('uclient-fetch','bin/uclient-fetch')]:
    src=bins/binary;assert src.is_file() and not src.is_symlink()
    with src.open('rb') as f:header=f.read(20)
    assert header[:6]==b'\x7fELF\x02\x01' and header[18:20]==b'\xb7\x00',(binary,'not an AArch64 ELF')
    p=dest(rel);shutil.copyfile(src,p);p.chmod(0o755);receipts[rel]=sha(p)
for rel in ['sbin/validate_data','sbin/kmodloader']:
    os.link(root/'sbin/uci',dest(rel))
for rel in ['bin/ipcalc.sh','lib/netifd/dhcp-get-server.sh','sbin/ifstatus','sbin/devstatus','sbin/ifup']:
    dest(rel).symlink_to('/usr/libexec/system-rs')
for rel in ['lib/netifd/dhcp.script','lib/netifd/dhcpv6.script']:
    p=root/rel;assert p.is_file() and not p.is_symlink()
    backup=root/'usr/libexec/owrt-stock'/rel;backup.parent.mkdir(parents=True,exist_ok=True);shutil.copy2(p,backup)
    before,body=p.read_bytes().split(b'\n',1);assert before.startswith(b'#!');p=dest(rel)
    p.write_bytes(b'#!/sbin/netifd --wan-event\n'+body);p.chmod(0o755);receipts[rel]=sha(p)
print(json.dumps(receipts,sort_keys=True))
