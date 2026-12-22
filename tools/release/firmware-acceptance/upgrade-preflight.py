#!/usr/bin/env python3
"""Read-only, no-device sysupgrade -T across real mounted product files and archives."""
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


def run(cmd, **kwargs):
    return sp.run(cmd, check=True, stdout=sp.PIPE, stderr=sp.PIPE, **kwargs)


def main(args):
    out, *items = args
    if (len(items) not in (6, 12) or os.getuid() != 0 or os.uname().machine != 'aarch64'
        or not __debug__ or not all(os.environ.get(key) and os.environ[key] != os.readlink('/proc/self/ns/'+ns)
                                   for key, ns in [('OUTER_MNT','mnt'),('OUTER_NET','net')])):
        raise SystemExit('dedicated native ARM CI and private mount/network namespaces required')
    assert {n['ifname'] for n in json.loads(run(['ip','-j','link']).stdout)}=={'lo'}
    work = Path(out).resolve()
    work.mkdir(mode=0o700)
    products = []
    for label, src, path in zip(items[::3], items[1::3], items[2::3]):
        assert re.fullmatch(r'[a-z0-9._-]+',label)
        src, path = Path(src).resolve(), Path(path).resolve()
        b = 'sysupgrade-xiaomi_mi-router-ax3000t'
        with tarfile.open(path,'r:') as tf:
            fits = [m for m in tf.getmembers() if m.name == b+'/kernel']
            assert len(fits)==1 and fits[0].isreg() and 0 < fits[0].size < 16*1024**2
            kernel = tf.extractfile(fits[0]).read()
        fit, dtb = work/(label+'.fit'), work/(label+'.dtb')
        fit.write_bytes(kernel)
        run(['dumpimage','-T','flat_dt','-p','1','-o',str(dtb),str(fit)])
        model = run(['fdtget',str(dtb),'/','compatible']).stdout.decode().split()[0]
        assert model == 'xiaomi,mi-router-ax3000t'
        assert (src/'sbin/sysupgrade').exists() and (src/'usr/libexec/validate_firmware_image').exists()
        products.append((label, src, path, model, hashlib.sha256(path.read_bytes()).hexdigest()))
    assert len({p[0] for p in products})==len({p[1] for p in products})==len(products)
    chroot=shutil.which('chroot')
    env=dict(PATH='/usr/sbin:/usr/bin:/sbin:/bin',TZ='UTC',LC_ALL='C',HOME='/tmp')
    rows=[]
    for cli,source,_,model,_ in products:
        # Keep each extracted product read-only, exposing only a new tmpfs
        # and a null character device. No MTD, block device or host mount,
        # firmware updater daemon, host /dev, sysfs or writable system root.
        view=work/('view-'+cli);view.mkdir()
        run(['mount','--bind',str(source),str(view)])
        run(['mount','-o','remount,bind,ro',str(view)])
        for name,size in [('tmp','48m'),('dev','1m')]:
            point=view/name
            assert point.is_dir() and not point.is_symlink()
            run(['mount','-t','tmpfs','-o','mode=755,nosuid,size='+size,'tmpfs',str(point)])
        os.mknod(view/'dev/null',stat.S_IFCHR|0o666,os.makedev(1,3))
        assert list((view/'dev').iterdir())==[view/'dev/null']
        info=view/'tmp/sysinfo';info.mkdir()
        for img,_,path,_,h in products:
            staged=view/'tmp/image.bin'
            shutil.copyfile(path,staged)
            assert hashlib.sha256(staged.read_bytes()).hexdigest()==h
            for board,expected in [(model,True),('xiaomi,mi-router-ax3000t-ubootmod',False)]:
                (info/'board_name').write_text(board+'\n')
                # Only test mode; never invoke bare sysupgrade or any force flags.
                args=['/sbin/sysupgrade','-T','/tmp/image.bin']
                proc=sp.run([chroot,str(view),*args],env=env,stdout=sp.PIPE,stderr=sp.PIPE,timeout=25)
                response=run([chroot,str(view),'/usr/libexec/validate_firmware_image','/tmp/image.bin'],
                             env={**env,'SAVE_CONFIG':'1','VERBOSE':'1'},timeout=25)
                verdict=json.loads(response.stdout)
                row=dict(reader=cli,image=img,archive_sha256=h,board_fixture=board,
                         test_exit=proc.returncode,validator=verdict)
                rows.append(row)
                assert ((proc.returncode==0)==expected and bool(verdict['valid'])==expected
                        and bool(verdict['tests']['fwtool_device_match'])==expected), (row,proc.stderr[-900:])
                if expected:assert verdict['allow_backup'] and verdict['tests']['fwtool_signature']
            assert hashlib.sha256(staged.read_bytes()).hexdigest()==h
            staged.unlink()
        for mount in (view/'dev',view/'tmp',view):run(['umount',str(mount)])
    (work/'preflight.json').write_text(json.dumps({'scope':'installed read-only preflight, provided board identity, no flash/storage or configuration restore','results':rows},sort_keys=True,indent=2)+'\n')
    print(len(products),'readers ×',len(products),'complete images × 2 layout identities:', len(rows),'expected outcomes')


if __name__=='__main__':
    main(sys.argv[1:])
