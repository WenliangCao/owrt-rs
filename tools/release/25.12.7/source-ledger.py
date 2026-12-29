#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Generate a complete object-level feed / component index and Linux tar delta.

Input directories contain read-only git repositories named NAME.git and public
linux6.tar.xz/linux7.tar.xz. No network, private data or host extraction.
"""
import argparse
import contextlib
import gzip
import hashlib
from pathlib import Path
import subprocess
import tarfile

REPOS = {
    'packages': ('093d551675b1119a06ef224d419905e8d6b2af1a','68f46d5b72031fee03fb43cce1ec09899c4e7dc2'),
    'luci': ('75a306df84a020c57a631ef5b4c02ace56d93387','4574ce50db23612dffab7edd4ea2c3ac4bdc72c6'),
    'routing': ('48c808034414a2112cf9d5261a20a320e8d0d170','bfe1c696846e6c5bf69df97d155f639879cf9729'),
    'telephony': ('2618106d5846a4a542fdf5809f0d3ed228ce439b','c58ec5a6703966dcccb53d0919698c8aba3a9ef5'),
    'video': ('094bf58da6682f895255a35a84349a79dab4bf95','094bf58da6682f895255a35a84349a79dab4bf95'),
    'iwinfo': ('66bdd1a071895d91babc9b9228bb84626bbce226','fddb86425d7ac61b7366a43236647ab7756768cc'),
    'owut': ('9b51eeec3ec3fb583901b5b7b2af1a6784aea5b6','66b7fee49882efaa5fcdef6f7ada70d9adec23e3'),
    'odhcpd': ('5d7be43f8b9dec0eb47e245cfab81108bb131273','f2d9ebda9e0c3c4d6c725157ea8f09587103a7c5'),
    'libubox': ('7dd127841e82eb1cfb61185da37dde7b9bd9ba6d','ff13b89e82e64cdd7853419504e51ec0c7e487e0'),
    'uhttpd': ('373145f72c884c36a2b16f7f47e74ffae06bd754','93b05e0b65d91c23c5aa8fdde378df1f174ec71d'),
    'ucode': ('85922056ef7abeace3cca3ab28bc1ac2d88e31b1','b885dd0fe1e974551fb1233ca5f3aa74d80b74d9'),
}
TARS = {'linux6.tar.xz':('linux-6.12.112','164dc9d1f6c93c61a15e1f071c48379b467f2b17c469cce7223471968208ed03'),
        'linux7.tar.xz':('linux-6.12.122','9996dbb27157f37ead16b49d64fef540a5a49e87165aeb129dd088d1dfc18f3a')}


ZLIB = {
    'zlib-1.3.1.tar.zst':('zlib-1.3.1','6558577038f4839057fad93afb295bf32e84dc9bd2c33512d40a5eab6d4889ef'),
    'zlib-1.3.2.tar.xz':('zlib-1.3.2','d7a0654783a4da529d1bb793b7ad9c3318020af77667bcae35f95d0e42a792f3'),
}

BACKPORTS = {
    'backports-6.18.55.tar.zst':('backports-6.18.55','ca3666d1b89a0399747fb9b9fd7b0a4d0a1568548198d800acaf7ca0e8659979'),
    'backports-6.18.67.tar.zst':('backports-6.18.67','6c73e62e94ac5c8fcf3c7494a3692744cc4dd3dfe8da2a22539639ef7f39c70e'),
}


@contextlib.contextmanager
def archive_for(src):
    if src.suffix != '.zst':
        with tarfile.open(src,'r|xz') as archive:
            yield archive
    else:
        with subprocess.Popen(['zstd','-qdc','--',str(src)],stdout=subprocess.PIPE) as dec:
            with tarfile.open(fileobj=dec.stdout,mode='r|') as archive:
                yield archive
            while dec.stdout.read(65536):
                pass
            if dec.wait():raise ValueError(src)


def git_rows(git):
    rows = ['project\tstatus\told_mode\tnew_mode\told_blob\tnew_blob\tpath']
    for name,(old,new) in REPOS.items():
        if old==new:
            print(f'{name}: same pinned object {old}'); continue
        data = subprocess.check_output(['git','-C',str(git/(name+'.git')),'diff','--raw',
                 '--no-renames','--no-abbrev','-z',old,new,'--']).decode().split('\0')
        for meta, path in zip(data[:-1:2], data[1::2], strict=True):
            om,nm,ob,nb,flag=meta[1:].split()
            if any(c in path for c in '\t\n'): raise ValueError(path)
            rows.append('\t'.join((name,flag,om,nm,ob,nb,path)))
        print(f'{name}: {len(data)//2} paths')
    return rows


def tar_rows(tree, tars):
    snapshots = []
    for name,(prefix,digest) in tars.items():
        src=tree/name
        with src.open('rb') as fp:
            if hashlib.file_digest(fp,'sha256').hexdigest()!=digest:raise ValueError(src)
        snap={}
        with archive_for(src) as archive:
            for info in archive:
                if info.isdir():continue
                if not info.name.startswith(prefix+'/'):raise ValueError(info.name)
                path=info.name[len(prefix)+1:]
                if path in snap or any(c in path for c in '\t\n'):raise ValueError(path)
                if info.isreg():
                    with archive.extractfile(info) as inp: value=hashlib.file_digest(inp,'sha256').hexdigest()
                elif info.issym() or info.islnk():
                    value=hashlib.sha256(info.linkname.encode()).hexdigest()
                else:raise ValueError((path,info.type))
                snap[path]=(info.type.decode(),format(info.mode,'04o'),value)
        snapshots.append(snap)
    a,b=snapshots
    rows=['status\told_type\told_mode\told_sha256\tnew_type\tnew_mode\tnew_sha256\tpath']
    for path in sorted(a.keys()|b.keys()):
        if a.get(path)==b.get(path):continue
        rows.append('\t'.join(('A' if path not in a else 'D' if path not in b else 'M',
                     *a.get(path,('-','-','-')),*b.get(path,('-','-','-')),path)))
    print('tar file entries old/new:',len(a),len(b))
    return rows


if __name__ == '__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('kind',choices=('projects','linux','backports','zlib'));p.add_argument('source',type=Path);p.add_argument('out',type=Path);p.add_argument('--check',action='store_true')
    x=p.parse_args()
    rows=git_rows(x.source) if x.kind=='projects' else tar_rows(x.source, {'linux':TARS,'backports':BACKPORTS,'zlib':ZLIB}[x.kind])
    result=('\n'.join(rows)+'\n').encode()
    if x.check:
        stored=x.out.read_bytes()
        if result != (gzip.decompress(stored) if x.out.suffix=='.gz' else stored):raise SystemExit('ledger differs')
    else:x.out.write_bytes(gzip.compress(result,mtime=0) if x.out.suffix=='.gz' else result)
    print(f'{len(rows)-1} paths, sha256={hashlib.sha256(result).hexdigest()}')
