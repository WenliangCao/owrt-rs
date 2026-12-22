#!/usr/bin/env python3
"""Check all produced program/package identities and the two actual clean firmware bytes."""
import hashlib
from pathlib import Path
import re
import sys

COMPARE=('build.txt','source-root.manifest','original-luci-packages.sha256','root-member.json',
         'owners.json','linux-scope.json','linux-5341-scope.tsv.gz','elf-dependencies.json')
EXTRA={'liblucihttp0','liblucihttp-ucode','rpcd-mod-luci','rpcd-mod-rrdns','ucode-mod-html'}


def check(a,b,source):
    assert re.fullmatch('[a-f0-9]{40}',source) and a.resolve()!=b.resolve()
    for f in COMPARE:
        assert (a/f).read_bytes()==(b/f).read_bytes(),f
    mapping=dict(line.split(' - ') for line in (a/'source-root.manifest').read_text().splitlines())
    assert len(mapping)==164 and mapping['base-files']=='1722~be3d18fc70'
    family={p for p in mapping if p=='luci' or p.startswith('luci-')}
    assert len(family)==19 and EXTRA<=mapping.keys()
    expected={f'{p}-{mapping[p]}.apk' for p in family|EXTRA}
    pairs=[line.split() for line in (a/'original-luci-packages.sha256').read_text().splitlines()]
    assert len(pairs)==len(expected) and all(len(row)==2 and re.fullmatch('[0-9a-f]{64}',row[0]) for row in pairs)
    assert {row[1] for row in pairs}==expected
    lines=(a/'build.txt').read_text().splitlines()
    assert lines[0]==source and len(lines)==23
    programs=[line.split() for line in lines[1:]]
    assert len({r[1] for r in programs})==22 and all(len(r)==4 and re.fullmatch('[0-9a-f]{64}',r[0]) for r in programs)
    assert any(r[1]=='owrt_luci_browser.wasm' for r in programs)
    final,=(a.glob('*sysupgrade.bin'));peer,=(b.glob('*sysupgrade.bin'))
    content=final.read_bytes()
    assert content==peer.read_bytes()
    print(f'{len(programs)} complete build entries; {len(pairs)} original LuCI-feed APK hashes '
          f'({len(family)} luci names + {len(EXTRA)} native feed dependencies); '
          f'{len(COMPARE)} complete receipts; {len(content)} identical firmware bytes: '+hashlib.sha256(content).hexdigest())


if __name__=='__main__':
    check(Path(sys.argv[1]),Path(sys.argv[2]),sys.argv[3])
