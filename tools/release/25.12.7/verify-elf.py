#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Verify the installed AArch64 userspace ELF dependency graph without executing it.

Uses program headers even when release tooling removed all ELF section headers.
This is loader/name/architecture coverage, not a proof of symbol or IPC behavior.
"""
from collections import Counter
import json
import os
from pathlib import Path, PurePosixPath
import re
import struct
import subprocess as sp
import sys

def inside(root,name):
    pending=list(PurePosixPath(name).parts); done=[]; depth=0
    while pending:
        part=pending.pop(0)
        if part in ('/',''):done=[];continue
        if part=='.':continue
        if part=='..':
            if done:done.pop()
            continue
        p=root.joinpath(*done,part)
        if p.is_symlink():
            depth+=1
            if depth>40:raise ValueError(('too many links',name))
            pending=list(PurePosixPath(os.readlink(p)).parts)+pending
        else:done.append(part)
    return root.joinpath(*done)

def elf64(p):
    # The actual root has a root-only, zero-byte /lib/apk/db/lock. Its
    # length alone rules out even the four-byte ELF magic. Do not ignore
    # PermissionError for non-empty files; the full scanner reads the
    # extracted firmware via a private read-only mount.
    if p.stat().st_size==0:return None
    with p.open('rb') as f:h=f.read(20)
    if not h.startswith(b'\x7fELF'):return None
    if len(h)<20 or h[4:6]!=bytes((2,1)) or struct.unpack_from('<H',h,18)[0]!=183:
        raise ValueError(f'not a little-endian AArch64 userspace ELF: {p}')
    return struct.unpack_from('<H',h,16)[0]

def check(root):
    root=root.resolve(); seen={}; report={}; counts=Counter()
    defaults=['/lib','/usr/local/lib','/usr/lib']
    conf=root/'etc/ld-musl-aarch64.path'
    if conf.exists():defaults=[s for s in re.split(r'[:\n]',conf.read_text()) if s]
    if not all(s.startswith('/') for s in defaults):raise ValueError(defaults)
    for p in sorted(root.rglob('*')):
        n='/'+p.relative_to(root).as_posix()
        if not n.startswith(('/bin/','/sbin/','/lib/','/usr/')) or n.startswith(('/lib/firmware/','/lib/modules/')) or p.is_symlink() or not p.is_file():continue
        k=(p.stat().st_dev,p.stat().st_ino)
        if k in seen:continue
        etype=elf64(p)
        if etype not in (2,3):continue
        seen[k]=n
        proc=sp.run(['readelf','-W','-l','-d',str(p)],text=True,capture_output=True,check=True)
        data=proc.stdout
        interp=re.findall(r'Requesting program interpreter: ([^\]]+)',data)
        needed=re.findall(r'\(NEEDED\).*?\[([^\]]+)\]',data)
        search=[]
        for entry in re.findall(r'\((?:RUNPATH|RPATH)\).*?\[([^\]]+)\]',data):
            for part in entry.split(':'):
                part=part.replace('${ORIGIN}',str(PurePosixPath(n).parent)).replace('$ORIGIN',str(PurePosixPath(n).parent))
                if not part.startswith('/') or '$' in part:raise ValueError((n,'uncertain search path',part))
                search.append(part)
        if interp:
            if len(interp)!=1 or interp!=['/lib/ld-musl-aarch64.so.1'] or elf64(inside(root,interp[0]))!=3:raise ValueError((n,'interpreter',interp))
            counts['interpreted']+=1
        deps={}
        for d in needed:
            if '/' in d:raise ValueError((n,'nonstandard needed path',d))
            for directory in search+defaults:
                q=inside(root,directory+'/'+d)
                if q.is_file():
                    if elf64(q)!=3:raise ValueError((n,d,q))
                    deps[d]='/'+q.relative_to(root).as_posix()
                    break
            else:raise ValueError((n,'unresolved DT_NEEDED',d))
        counts['objects']+=1;counts['DT_NEEDED_edges']+=len(needed);report[n]={'interpreter':interp,'dependencies':deps}
    if not counts['interpreted'] or not counts['DT_NEEDED_edges']:raise ValueError(('empty verification',counts))
    return dict(counts),report

if __name__=='__main__':
    counts,graph=check(Path(sys.argv[1]))
    if len(sys.argv)>2:
        body=json.dumps({'counts':counts,'objects':graph},sort_keys=True,indent=2)+'\n'
        if sys.argv[2]=='-':
            sys.stdout.write(body)
            raise SystemExit(0)
        Path(sys.argv[2]).write_text(body)
    print(counts)
