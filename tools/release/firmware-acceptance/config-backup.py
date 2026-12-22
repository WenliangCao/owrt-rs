#!/usr/bin/env python3
"""Real sysupgrade -b/-r with purely synthetic data on new private overlayfs mounts (no image install)."""
import contextlib
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess as sp
import sys
import tarfile


def run(cmd,**kw):
    p=sp.run(cmd,stdout=sp.PIPE,stderr=sp.PIPE,timeout=40,**kw)
    if p.returncode:
        # Only normal diagnostics from these public synthetic fixtures.
        raise RuntimeError((cmd,p.returncode,p.stderr.decode(errors='replace')[-1600:],p.stdout.decode(errors='replace')[-300:]))
    return p


def main(args):
    out,*parts=args
    assert len(parts) in (4,8) and __debug__ and os.getuid()==0 and os.uname().machine=='aarch64'
    for ns,key in [('mnt','OUTER_MNT'),('net','OUTER_NET')]:
        assert os.environ.get(key) and os.environ[key]!=os.readlink('/proc/self/ns/'+ns)
    assert {i['ifname'] for i in json.loads(run(['ip','-j','link']).stdout)}=={'lo'}
    dest=Path(out).resolve();dest.mkdir(mode=0o700)
    products={n:Path(r).resolve() for n,r in zip(parts[::2],parts[1::2])}
    assert len(products)==len(parts)//2 and all(re.fullmatch(r'[a-z0-9-]+',n) for n in products)
    outer_root=Path(os.environ['RUNNER_TEMP']).resolve()
    assert dest.is_relative_to(outer_root) and all(v.is_relative_to(outer_root) and v!=outer_root for v in products.values())
    env=dict(PATH='/usr/sbin:/usr/bin:/sbin:/bin',TZ='UTC',LC_ALL='C',HOME='/tmp')
    def execute(root,*args,**kw):
        return run([shutil.which('chroot'),str(root),*args],env=env,**kw).stdout
    @contextlib.contextmanager
    def view(label,lower):
        w=dest/label;w.mkdir()
        upper=w/'upper';work=w/'work';root=w/'root'
        for d in (upper,work,root):d.mkdir()
        for d in [lower,upper,work]:assert not any(c in str(d) for c in ',:\\')
        run(['mount','-t','overlay','overlay','-o',f'lowerdir={lower},upperdir={upper},workdir={work}',str(root)])
        try:
            for n in ('dev','tmp','proc','sys'):
                assert not (root/n).is_symlink()
                (root/n).mkdir(exist_ok=True)
            run(['mount','-t','tmpfs','-o','mode=755,nosuid,noexec,size=1m','tmpfs',str(root/'dev')])
            os.mknod(root/'dev/null',stat.S_IFCHR|0o666,os.makedev(1,3))
            # Original tar_print_member obtains regular tar padding from /dev/zero.
            os.mknod(root/'dev/zero',stat.S_IFCHR|0o444,os.makedev(1,5))
            run(['mount','-t','tmpfs','-o','mode=755,nosuid,size=24m','tmpfs',str(root/'tmp')])
            # S10boot normally creates both before any service-management
            # or backup request; keep the genuine paths, not a fake lock.
            (root/'tmp/lock').mkdir(mode=0o1777)
            (root/'tmp/lock').chmod(0o1777)
            (root/'tmp/run').mkdir(mode=0o755)
            run(['mount','-t','proc','-o','ro,nosuid,nodev,noexec','proc',str(root/'proc')])
            assert {v.name for v in (root/'dev').iterdir()}=={'null','zero'} and not list((root/'sys').iterdir())
            detected=execute(root,'/bin/sh','-c','. /lib/functions.sh; . /lib/upgrade/common.sh; rootfs_type').strip()
            assert detected==b'overlay',('expected an actual overlayfs, not a bypass of the RAM guard',detected)
            yield root
        finally:
            run(['umount','--recursive',str(root)])
    def fixtures(root,host):
        return {
            'system':f"config system 'system'\n option hostname '{host}'\n".encode(),
            'network':b"config interface 'wan'\n option proto 'dhcp'\n list dns '192.0.2.53'\n list dns '2001:db8::53'\n",
            'qa_upgrade':b"config sample 'order'\n list item 'first'\n list item 'second'\n"}
    archives={};rows=[]
    for name,src in products.items():
        with view('save-'+name,src) as r:
            hostname='saved-'+name
            contents=fixtures(r,hostname)
            for n,data in contents.items():(r/'etc/config'/n).write_bytes(data)
            execute(r,'/etc/init.d/cron','disable')
            execute(r,'/sbin/sysupgrade','-b','/tmp/backup.tgz')
            backup=r/'tmp/backup.tgz'; assert backup.is_file() and 0<backup.stat().st_size<4*1024*1024
            # This archive is produced ONLY in the public, synthetic source.
            # Never include it in published receipts; check material before restoring.
            with tarfile.open(backup,'r:gz') as tf:
                members={m.name.lstrip('/'):m for m in tf.getmembers()}
                assert all('..' not in Path(n).parts and n.startswith('etc/') for n in members)
                for n,data in contents.items():assert tf.extractfile(members['etc/config/'+n]).read()==data
                startup=tf.extractfile(members['etc/uci-defaults/10_disable_services']).read().splitlines()
                assert b'/etc/init.d/cron disable' in startup
            here=dest/('synthetic-'+name+'.tgz');shutil.copyfile(backup,here);archives[name]=here
    for target,src in products.items():
        for source,bundle in archives.items():
            with view('restore-'+source+'-to-'+target,src) as r:
                other=fixtures(r,'before-restore')
                (r/'etc/config/system').write_bytes(other['system'])
                execute(r,'/etc/init.d/cron','enable')
                assert execute(r,'/sbin/uci','-q','get','system.system.hostname').strip()==b'before-restore'
                assert not (r/'etc/config/qa_upgrade').exists()
                shutil.copyfile(bundle,r/'tmp/backup.tgz')
                execute(r,'/sbin/sysupgrade','-r','/tmp/backup.tgz')
                want=fixtures(r,'saved-'+source)
                for n,data in want.items():assert (r/'etc/config'/n).read_bytes()==data
                def get(key):return execute(r,'/sbin/uci','-q','get',key).decode().strip()
                assert get('system.system.hostname')=='saved-'+source
                assert get('network.wan.proto')=='dhcp' and get('network.wan.dns')=='192.0.2.53 2001:db8::53'
                assert get('qa_upgrade.order.item')=='first second'
                restored=(r/'etc/uci-defaults/10_disable_services').read_bytes().splitlines()
                assert b'/etc/init.d/cron disable' in restored
                rows.append(dict(source=source,target=target,fields=['hostname','WAN protocol','ordered DNS list',
                    'ordered custom list','restored normal disabled-service hook (not executed)'],files=len(want)))
    for p in archives.values():p.unlink()
    (dest/'config-backup.json').write_text(json.dumps({'scope':'public products; synthetic settings; real private overlayfs and stock backup/restore entry points; no installation, UBI, power loss or hardware','restores':rows},sort_keys=True,indent=2)+'\n')
    print(len(products),'independent synthetic configuration backups;',len(rows),'fresh cross-product restores passed')


if __name__=='__main__':main(sys.argv[1:])
