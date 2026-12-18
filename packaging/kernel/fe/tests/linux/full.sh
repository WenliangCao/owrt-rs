#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Isolated full Image builds. Never load a module or write a boot device.
set -euo pipefail
export LC_ALL=C ARCH=arm64
export KBUILD_BUILD_TIMESTAMP='Sun Dec 06 00:00:00 UTC 2026' KBUILD_BUILD_USER=ci
export KBUILD_BUILD_HOST=owrt KBUILD_BUILD_VERSION=1
here=$(cd "$(dirname "$0")" && pwd)
kernel=$(realpath "${1:?linux-6.12.112.tar.xz}")
archive=$(realpath "${2:?OpenWrt 981c978e tar.gz}")
sdk=$(realpath "${FE_LINUX:?prepared Filogic Linux headers}")
cross=${CROSS_COMPILE:?Filogic SDK compiler prefix}
[[ $(sha256sum "$sdk/.config" | cut -d' ' -f1) == 8ff48edf1af6d91767d3e12e92589bfa977b2df172be5480b3af737b6cb43484 ]]
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
"$here/unpack.sh" "$kernel" "$archive"
k=$work/linux-6.12.112
m=$k/drivers/net/ethernet/mediatek
cmp "$k/include/linux/soc/mediatek/mtk_wed.h" "$sdk/include/linux/soc/mediatek/mtk_wed.h"
cp "$sdk/.config" "$k/.config"
make -C "$k" olddefconfig
"$k/scripts/diffconfig" "$sdk/.config" "$k/.config" >config.diff
cat config.diff
if grep -Ev '^[ +]RUSTC_' config.diff; then echo "unexpected SDK config drift" >&2; exit 1; fi

build() {
    local mode=$1 kind=$2 symbol=t
    make -C "$k" -j"${JOBS:-3}" KCFLAGS=-g0 OWRT_FE="$mode" Image
    "${cross}nm" --defined-only "$k/vmlinux" >symbols
    if [[ $mode == rust ]]; then symbol=T; fi
    for entry in mtk_probe mtk_napi_tx; do
        [[ $(grep -c " $symbol $entry$" symbols) == 1 ]]
        [[ $(grep -Ec " [Tt] $entry$" symbols) == 1 ]]
    done
    if [[ $kind == plain ]] && grep -q ' fe_direct_init$' symbols; then exit 1; fi
    echo "profile=$mode kind=$kind"
    "${cross}size" "$k/vmlinux"
    cp "$k/arch/arm64/boot/Image" "$kind-$mode"
    sha256sum "$kind-$mode"
    "$here/boot.sh" "$kind-$mode" "$kind" | tee "$kind-$mode.log"
    if [[ $kind == direct && ${FE_PROFILE:-0} == 1 ]]; then
        "$here/boot.sh" "$kind-$mode" profile "$k/vmlinux"
    fi
}

build c plain
cp plain-c untouched
"$here/../../stage.sh" "$k"
build rust plain
build c plain
cmp untouched plain-c
"$here/instrument.sh" "$m"
for mode in c rust; do
    build "$mode" direct
    expected='other_delivered=0 other_drops=1 malformed=0'
    if [[ $mode == rust ]]; then expected='other_delivered=1 other_drops=0 malformed=2'; fi
    grep -F "$expected" "direct-$mode.log"
    sed -nE 's/^.*fe-xdp-direct: .* digest=([0-9a-f]{8})$/\1/p' "direct-$mode.log" >"xdp-$mode"
    [[ $(wc -l <"xdp-$mode") == 1 ]]
    sed -nE 's/^.*(fe-(direct|payload|qdma): .*)$/\1/p' "direct-$mode.log" >"paired-$mode"
done
diff -u paired-c paired-rust
diff -u xdp-c xdp-rust
if [[ ${FE_SCREEN:-0} == 1 ]]; then
    python3 "$here/screen.py" "$work/direct-c" "$work/direct-rust"
fi
echo FE-IMAGE-PAIR-PASS
