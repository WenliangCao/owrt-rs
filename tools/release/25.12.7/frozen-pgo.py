#!/usr/bin/env python3
"""Materialize and validate the measured non-executable input; never silently retrain."""
from pathlib import Path
import gzip
import hashlib
import json
import subprocess as sp
import sys

def materialize(root, dest, revision):
    manifest=root/'manifests/dnsmasq-pgo-frozen-25.12.7.json'
    packed=root/'manifests/dnsmasq-pgo-25.12.7.profdata.gz'
    m=json.loads(manifest.read_text())
    for path,expected in m['git_inputs'].items():
        obj=sp.check_output(['git','-C',root,'rev-parse',f'{revision}:{path}'],text=True).strip()
        if obj!=expected:raise ValueError(f'PGO source/tool input changed: {path}. Explicitly retrain and review new data.')
    if hashlib.file_digest(packed.open('rb'),'sha256').hexdigest()!=m['gzip_sha256']:
        raise ValueError('raw fixture archive differs from recorded input')
    if not 0<m['raw_bytes']<4*1024*1024:raise ValueError('unexpected profile size')
    with gzip.open(packed,'rb') as fp:data=fp.read(m['raw_bytes']+1)
    if len(data)!=m['raw_bytes'] or hashlib.sha256(data).hexdigest()!=m['raw_sha256']:
        raise ValueError('training counters differ from recorded input')
    with dest.open('xb') as f:f.write(data)
    print(m['raw_sha256'])

if __name__=='__main__':
    root=Path(sys.argv[1]).resolve(); dest=Path(sys.argv[2])
    if sp.check_output(['git','-C',root,'status','--porcelain']).strip():
        raise SystemExit('PGO input validation requires a clean source checkout')
    materialize(root,dest,'HEAD')
