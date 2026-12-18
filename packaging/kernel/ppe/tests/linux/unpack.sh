#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Invoked from a new, private temporary directory only.
set -euo pipefail
work=$PWD
kernel=$1
archive=$2
[[ ! -e linux-6.12.112 && ! -e target && ! -e scripts ]]
[[ $(sha256sum "$kernel" | cut -d' ' -f1) == 164dc9d1f6c93c61a15e1f071c48379b467f2b17c469cce7223471968208ed03 ]]
[[ $(sha256sum "$archive" | cut -d' ' -f1) == b17aacd2ee31faf64c1d8d99bdb194ae1a4ff68e008ca4f6a504a9985b134174 ]]
prefix=openwrt-981c978eff636fc7d81f0ed17b00e2a6317c949a
tar -xzf "$archive" --strip-components=1 "$prefix"/target/linux/{generic,mediatek} \
    "$prefix"/scripts/patch-kernel.sh
xz -T1 -dc "$kernel" | tar -xf -
k=$work/linux-6.12.112
cp -a target/linux/{generic/files,mediatek/files,mediatek/files-6.12}/. "$k/"
for folder in generic/backport generic/pending generic/hack mediatek/patches; do
    sh scripts/patch-kernel.sh "$k" "target/linux/$folder-6.12" '*.patch' >>patch.log \
        || { tail -25 patch.log; exit 1; }
done
[[ $(grep -c ^Applying patch.log) == 637 ]]
