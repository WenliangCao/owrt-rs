#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Optional offline firmware replay. Requires three original 25.12.6 images.
# Keep firmware and unpacked files in a private temporary directory.
set -eu
linux=$(realpath "${1:?OpenWrt patched Linux 6.12.112 required}")
ax=$(realpath "${2:?Xiaomi AX3000T sysupgrade.bin required}")
rfb=$(realpath "${3:?MT7986A RFB NAND sysupgrade.bin required}")
r4=$(realpath "${4:?BPI-R4 sysupgrade.itb required}")
cd "$(dirname "$0")"
WO_IMAGES=$(mktemp -d)
export WO_IMAGES
trap 'rm -rf -- "$WO_IMAGES"' EXIT
sha256sum -c - <<DIGEST
286dbbaf16588c22daeaf6dbc8ca02573a1c30fbeb8592e3ba58b865c8726043  $ax
626f70f82c6bb06fc3fbab66a0624844fa2945faf4da17ef3cafe78b0c89d59c  $rfb
a29542944de5479e545646ff2f5bbc9e8c8c8984818950fe563084ce0499cf57  $r4
DIGEST
(
    cd "$WO_IMAGES"
    tar -xOf "$ax" --wildcards '*/root' >ax.root
    tar -xOf "$rfb" --wildcards '*/root' >rfb.root
    dumpimage -T flat_dt -p 6 -o r4.root "$r4" >/dev/null
    dir=lib/firmware/mediatek
    unsquashfs -cat ax.root "$dir/mt7981_wo.bin" >mt7981_wo.bin
    for id in 0 1; do
        unsquashfs -cat rfb.root "$dir/mt7986_wo_$id.bin" >"mt7986_wo_$id.bin"
        unsquashfs -cat r4.root "$dir/mt7988/mt7988_wo_$id.bin" >"mt7988_wo_$id.bin"
    done
    sha256sum -c - <<'DIGEST'
4c268aed7c9ebd7fdd9afc6d2f93e64e108e335626b7b025d7ab7c80704684d8  mt7986_wo_0.bin
b60e9930e507b9e8228ba229c3ba6d1e4736d34720c744aeb2f85a9c8e5d3f29  mt7986_wo_1.bin
a00b95235a9baa850fe5e9c08562b54279bb5528abad207de6f2e649a8009b15  mt7988_wo_0.bin
6d9123b4e8400f93fc40cfe1adcfe67c5a2e9d7c07c168ca05f0eba739e8d39f  mt7988_wo_1.bin
DIGEST
)
./run.sh "$linux" "$WO_IMAGES/mt7981_wo.bin" "${5-}"
