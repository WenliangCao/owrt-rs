#!/usr/bin/env python3
"""Supply only the missing upstream package history count for an official source tar."""
from pathlib import Path
import csv,hashlib,sys
def prepare(repo,tree):
    recipe=tree/'package/base-files/Makefile';rules=tree/'rules.mk'
    if hashlib.sha256(recipe.read_bytes()).hexdigest()!='08103be9602a2a6b4b20d13e2fa5ee646100f03b1356efd3e6d5eaf2a02a9009' or hashlib.sha256(rules.read_bytes()).hexdigest()!='11a51c7597da4d013e24b3e670e6760f2392e258b90951bba2db2b91154edef5':
        raise ValueError('unexpected upstream count semantics or base package')
    if (tree/'version').read_text().strip()!='r33553-be3d18fc70':raise ValueError('wrong official source revision')
    with (repo/'manifests/ax3000t-stock-openwrt-25.12.7/packages.tsv').open() as f:
        rec,=[r for r in csv.DictReader(f,delimiter='\t') if r['package']=='base-files']
    if rec['25.12.7']!='1722~be3d18fc70':raise ValueError('wrong published base-files version')
    # The pinned tag's package/base-files path has 1722 commits; the
    # historical count (not the UTC time fallback of a .git-less tar) is
    # metadata from the canonical upstream build. Limit it to this one
    # Makefile and preserve the original PKG_RELEASE/Package/VERSION logic.
    src=recipe.read_text();line='PKG_RELEASE:=$(COMMITCOUNT)\n'
    if src.count(line)!=1:raise ValueError('unexpected base-files recipe')
    recipe.write_text(src.replace(line,'ifeq ($(strip $(DUMP)),)\noverride COMMITCOUNT:=1722\nendif\n'+line))
if __name__=='__main__':prepare(Path(sys.argv[1]),Path(sys.argv[2]))
