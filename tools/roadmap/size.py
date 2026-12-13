"""Read-only inputs. Build scratch compression proxies, not bootable firmware."""
import csv
import hashlib
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile

if not __debug__ or os.geteuid() == 0 or Path('/etc/openwrt_release').exists():
    sys.exit('Use an unprivileged off-device Linux lab with assertions on')
if len(sys.argv)!=5:
    sys.exit('usage: size.py V_ROOT BASE_NETIFD PROFILES PLAN')
v, base, profiles, plan = (Path(s).resolve(strict=True) for s in sys.argv[1:])
repo=Path(__file__).resolve().parents[2]
s4=repo/'packaging/image/mt7981b/owrt-s4.init'
paths={'netifd':'sbin/netifd','httpd':'usr/sbin/uhttpd','rpcd':'sbin/rpcd','dnsmasq':'usr/sbin/dnsmasq'}
binaries={level:{dst:profiles/level/(key+'-rs') for key,dst in paths.items()} for level in ['3','s']}


def elf(p):
    def read(opt):
        return subprocess.check_output(['readelf','-W',opt,p]).decode()
    assert 'AArch64' in read('-h') and 'INTERP' not in read('-l') and '(NEEDED)' not in read('-d')
    return sum(int(x,16) for x in re.findall(r'\]\s+\.text\s+\S+\s+\S+\s+\S+\s+([0-9a-f]+)',read('-S')))


out=csv.writer(sys.stdout,lineterminator='\n')
out.writerow('trial modified_count input_bytes text_bytes squashfs_bytes sha256'.split())
for tag, edits in [
    ('V',{}),('AA',{}),
    ('main',{'sbin/netifd':base}),
    ('netifd',{'sbin/netifd':binaries['3']['sbin/netifd']}),
    ('shipping-delta',{'sbin/netifd':binaries['3']['sbin/netifd'],'etc/init.d/owrt-s4':s4}),
    ('standalone-probe',{'sbin/netifd':binaries['3']['sbin/netifd'],'etc/init.d/owrt-s4':s4,
                         'usr/libexec/wan-plan':plan}),
    ('opt3',binaries['3']),('opt-s',binaries['s'])
]:
    with tempfile.TemporaryDirectory() as scratch:
        temp=Path(scratch)
        src=temp/'tree'
        shutil.copytree(v,src,symlinks=True)
        for dst, inp in edits.items():
            dest=src/dst
            assert not dest.is_symlink() and dest.resolve().is_relative_to(src)
            shutil.copyfile(inp,dest)
            dest.chmod(0o755)
        image=temp/'proxy'
        subprocess.run(['mksquashfs',src,image,'-comp','xz','-b','262144','-noappend','-no-xattrs',
                        '-all-root','-all-time','0','-mkfs-time','0','-processors','1','-nopad',
                        '-quiet','-no-progress'],check=True,capture_output=True,timeout=240)
        raw=image.read_bytes()
        digest=hashlib.sha256(raw).hexdigest()
        assert struct.unpack_from('<Q',raw,40)[0]==len(raw)
        if not edits:
            assert digest=='97b9367a30d6b4ba53c91e095de0b2fab8bededecbce1f13dcf8c6adbf183176',(len(raw),digest)
        for dst, inp in edits.items():
            recovered=subprocess.check_output(['unsquashfs','-cat',image,dst],stderr=subprocess.PIPE,timeout=30)
            assert recovered==inp.read_bytes(), dst
        code=sum(elf(p) for key,p in edits.items() if key!='etc/init.d/owrt-s4')
        out.writerow([tag,len(edits),sum(p.stat().st_size for p in edits.values()),code,len(raw),digest])
        sys.stdout.flush()
for label,p in [('baseline:sbin/netifd',base),('probe:wan-plan',plan)]:
    out.writerow([label,1,p.stat().st_size,elf(p),'',hashlib.sha256(p.read_bytes()).hexdigest()])
for level, edits in binaries.items():
    for key,p in edits.items():
        out.writerow([level+':'+key,1,p.stat().st_size,elf(p),'',hashlib.sha256(p.read_bytes()).hexdigest()])
