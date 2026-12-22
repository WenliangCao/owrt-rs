#!/usr/bin/env python3
"""A byte-identical checkout of every production input, not just a branch label."""
import re
import subprocess as sp
import sys
sha,head=sys.argv[1:]
if not all(re.fullmatch(r'[0-9a-f]{40}',arg) for arg in (sha,head)):raise ValueError('full Git IDs required')
sp.run(['git','merge-base','--is-ancestor',sha,head],check=True)
changed=sp.check_output(['git','diff','--name-only','-z',sha,head]).decode().split('\0')
exact={'.github/workflows/compare-25-12-7.yml','.github/workflows/wan-25-12-7.yml',
       '.github/workflows/stage-25-12-7.yml','.github/workflows/arm-control-25-12-7.yml','.github/workflows/requalify-25-12-7.yml',
       'tools/release/25.12.7/comparison-request','tools/release/25.12.7/matched-boot.sh',
       'tools/release/25.12.7/product-check.py','tools/release/25.12.7/product-vm.py',
       'packaging/kernel/ppe/tests/linux/cases.c','docs/releases/openwrt-25.12.7-audit.md'}
prefix=('tools/release/wan-acceptance/','tools/release/arm-acceptance/',
        'tools/release/firmware-acceptance/','docs/releases/openwrt-25.12.7-evidence/')
# Despite living under a QA directory this script is called by assemble.sh.
production = {'tools/release/firmware-acceptance/root-member.py'}
for path in filter(None,changed):
    if path in production or path not in exact and not path.startswith(prefix):
        raise SystemExit('Product or build recipe changed since assembly: '+path)
print('All production/assembly inputs still match',sha)
