#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Reconstruct just the caller/driver subset needed by the tests. This is
# NOT a substitute for an OpenWrt-prepared Linux tree for product builds.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
kernel=$(realpath "${1:?linux-6.12.112.tar.xz}")
archive=$(realpath "${2:?OpenWrt 981c978e tar.gz}")
out=$(realpath -m "${3:?new output directory}")
[[ $(sha256sum "$kernel" | cut -d' ' -f1) == 164dc9d1f6c93c61a15e1f071c48379b467f2b17c469cce7223471968208ed03 ]]
[[ $(sha256sum "$archive" | cut -d' ' -f1) == b17aacd2ee31faf64c1d8d99bdb194ae1a4ff68e008ca4f6a504a9985b134174 ]]
mkdir "$out"
cd "$out"
path=drivers/net/ethernet/mediatek
xz -T1 -dc "$kernel" | tar -xf - --strip-components=1 \
    linux-6.12.112/"$path" linux-6.12.112/include/linux/soc/mediatek \
    linux-6.12.112/net/netfilter/nf_flow_table_offload.c
python3 - "$archive" <<'PY'
import re
import subprocess
import sys
import tarfile

prefix = 'openwrt-981c978eff636fc7d81f0ed17b00e2a6317c949a/target/linux/'
series = ['generic/backport', 'generic/pending', 'generic/hack', 'mediatek/patches']
with tarfile.open(sys.argv[1]) as archive:
    paths = sorted(archive.getnames())
    for directory in series:
        for path in paths:
            if not (path.startswith(prefix + directory + '-6.12/') and path.endswith('.patch')):
                continue
            data = archive.extractfile(path).read()
            for hunk in re.split(br'(?=^--- (?:a/|/dev/null))', data, flags=re.M):
                if re.match(br'^--- (?:a/[^\n]+|/dev/null)\n\+\+\+ b/(?:drivers/net/ethernet/mediatek/|include/linux/soc/mediatek/|net/netfilter/nf_flow_table_offload\.c)', hunk):
                    subprocess.run(['patch', '-fs', '--fuzz=0', '-p1'], input=hunk, check=True)
PY
cd "$path"
sha256sum -c "$here/../common.sha256"
sha256sum -c "$here/../stock.sha256"
