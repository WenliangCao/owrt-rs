#!/usr/bin/env python3
"""Index two public, release-patched sources and the stock root trust inputs.
Apply separately each tag's package patches using its own patch-kernel.sh.
Use sources.openwrt.org archives with PKG_HASH from the pinned Makefiles.
No binary is executed, no private keys or certificate bodies are saved.
"""
import argparse
import csv
import gzip
import hashlib
import io
import os
from pathlib import Path
import re
import ssl
import stat

sha=lambda b:hashlib.sha256(b).hexdigest()
def snapshot(path):
    d={}
    for f in path.rglob('*'):
        if not (f.is_symlink() or f.is_file()):continue
        rel=f.relative_to(path).as_posix()
        typ=f.lstat().st_mode
        data=os.fsencode(os.readlink(f)) if f.is_symlink() else f.read_bytes()
        d[rel]=(oct(stat.S_IFMT(typ)|stat.S_IMODE(typ)),sha(data))
    return d

def output(args):
    dst=io.StringIO();w=csv.writer(dst,delimiter='\t',lineterminator='\n');w.writerow(['package','status','old_mode','new_mode','old_sha256','new_sha256','patched_path'])
    for package in ('busybox','dropbear'):
        old,new=(snapshot(args.src/(package+v)) for v in ('6','7'))
        changes=0
        for p in sorted(old.keys()|new.keys()):
            a,b=old.get(p),new.get(p)
            if a==b:continue
            changes+=1
            w.writerow([package,'M' if a and b else 'D' if a else 'A',(a or ('-','-'))[0],(b or ('-','-'))[0],(a or ('-','-'))[1],(b or ('-','-'))[1],p])
        print(f'{package}: {len(old)} -> {len(new)} paths; {changes} changed')
    trust=io.StringIO();w=csv.writer(trust,delimiter='\t',lineterminator='\n');w.writerow(['release','bundle_bytes','bundle_sha256','unique_certificates','versus_previous','entry_der_sha256'])
    roots=[]
    for ver,root in [('25.12.6',args.oldroot),('25.12.7',args.newroot)]:
        path=root/'etc/ssl/certs/ca-certificates.crt';data=path.read_bytes()
        pems=re.findall(r'-----BEGIN CERTIFICATE-----.*?-----END CERTIFICATE-----',data.decode('ascii'),re.S)
        ids={sha(ssl.PEM_cert_to_DER_cert(c)) for c in pems}
        assert len(ids)==len(pems)>0;roots.append(ids)
        w.writerow([ver,len(data),sha(data),len(ids),'complete-bundle','-'])
    for kind,old,new in [('added',roots[1],roots[0]),('removed',roots[0],roots[1])]:
        for elt in sorted(old-new):w.writerow(['25.12.7','-','-','-',kind,elt])
    for name,value in [('packages-patched.tsv.gz',gzip.compress(dst.getvalue().encode(),mtime=0)),('official-ca-bundles.tsv',trust.getvalue().encode())]:
        dest=args.out/name
        if args.check:
            # gzip OS header is not a source contract; compare actual contents.
            actual=dest.read_bytes()
            assert (gzip.decompress(actual)==gzip.decompress(value)) if name.endswith('.gz') else actual==value,name
        else:dest.write_bytes(value)
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    for n in ('src','oldroot','newroot','out'):p.add_argument(n,type=Path)
    p.add_argument('--check',action='store_true');output(p.parse_args())
