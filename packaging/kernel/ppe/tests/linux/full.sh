#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Rebuild two complete Linux Images. Do not put direct.c in any package.
set -euo pipefail
unset PPE_SCREEN
export LC_ALL=C ARCH=arm64
export KBUILD_BUILD_TIMESTAMP='Sun Dec 06 00:00:00 UTC 2026' KBUILD_BUILD_USER=ci
export KBUILD_BUILD_HOST=owrt KBUILD_BUILD_VERSION=1
here=$(cd "$(dirname "$0")" && pwd)
kernel=$(realpath "${1:?linux-6.12.112.tar.xz}")
archive=$(realpath "${2:?OpenWrt 981c978e tar.gz}")
sdk=$(realpath "${PPE_LINUX:?prepared Filogic Linux headers}")
cross=${CROSS_COMPILE:?Filogic SDK compiler prefix}
[[ $(sha256sum "$kernel" | cut -d' ' -f1) == 164dc9d1f6c93c61a15e1f071c48379b467f2b17c469cce7223471968208ed03 ]]
[[ $(sha256sum "$archive" | cut -d' ' -f1) == b17aacd2ee31faf64c1d8d99bdb194ae1a4ff68e008ca4f6a504a9985b134174 ]]
[[ $(sha256sum "$sdk/.config" | cut -d' ' -f1) == 8ff48edf1af6d91767d3e12e92589bfa977b2df172be5480b3af737b6cb43484 ]]
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
prefix=openwrt-981c978eff636fc7d81f0ed17b00e2a6317c949a
tar -xzf "$archive" --strip-components=1 "$prefix"/target/linux/{generic,mediatek} \
    "$prefix"/scripts/patch-kernel.sh
xz -T1 -dc "$kernel" | tar -xf -
k=$work/linux-6.12.112
path=drivers/net/ethernet/mediatek
m=$k/$path
cp -a target/linux/{generic/files,mediatek/files,mediatek/files-6.12}/. "$k/"
for folder in generic/backport generic/pending generic/hack mediatek/patches; do
    sh scripts/patch-kernel.sh "$k" "target/linux/$folder-6.12" '*.patch' >>patch.log \
        || { tail -25 patch.log; exit 1; }
done
[[ $(grep -c ^Applying patch.log) == 637 ]]
cmp "$k/include/linux/soc/mediatek/mtk_wed.h" "$sdk/include/linux/soc/mediatek/mtk_wed.h"
cp "$sdk/.config" "$k/.config"
make -C "$k" olddefconfig
"$k/scripts/diffconfig" "$sdk/.config" "$k/.config" >config.diff
cat config.diff
if grep -Ev '^[ +]RUSTC_' config.diff; then echo "unexpected SDK config drift" >&2; exit 1; fi

# Separate temporary external-module directory. The QEMU PID 1 always loads
# both oracles, including when checking a kernel built without test hooks.
mkdir -p fixture/"$path"
cp -a "$m/." fixture/"$path/"
mkdir -p fixture/include/linux/soc/mediatek
cp "$sdk/include/linux/soc/mediatek/mtk_wed.h" fixture/include/linux/soc/mediatek/
"$here/../../stage.sh" fixture
cp "$here"/{Kbuild,driver.h,lab.h,profile.h,oracle.c,candidate.c,cases.c} fixture/"$path/"
"$here/netfilter.sh" "$k" "$work/fixture/$path" "$sdk"
make -C "$sdk" M="$work/fixture/$path" -j"${JOBS:-3}" modules
ko=$work/fixture/$path/ppe_lab.ko
"$here/../../stage.sh" "$k"
for direct in no yes; do
    if [[ $direct == yes ]]; then
        cp "$here/direct.c" "$m/ppe_direct.c"
        printf '\nobj-y += ppe_direct.o\nCFLAGS_ppe_direct.o += -DPPE_DIRECT_TEST\n' >>"$m/Makefile"
    fi
    for mode in c rust; do
        # Same flags for both. -g0 restricts intermediate debug storage;
        # this is a kernel integration build, not a sysupgrade release.
        make -C "$k" -j"${JOBS:-3}" KCFLAGS=-g0 OWRT_PPE="$mode" Image
        "${cross}nm" --defined-only "$k/vmlinux" >symbols
        if [[ $mode == rust ]]; then
            grep -q ' T owrt_ppe_command$' symbols
            if grep -q ' T mtk_foe_entry_commit$' symbols; then exit 1; fi
        else
            grep -q ' T mtk_foe_entry_commit$' symbols
            if grep -q ' T owrt_ppe_command$' symbols; then exit 1; fi
        fi
        echo "profile=$mode direct=$direct"
        "${cross}size" "$k/vmlinux"
        img=$k/arch/arm64/boot/Image
        wc -c "$img"
        if [[ $direct == yes ]]; then
            "$here/boot.sh" "$ko" "$img" "$mode"
        else
            if grep -q ' t test_direct$' symbols; then exit 1; fi
            "$here/boot.sh" "$ko" "$img"
        fi
    done
done
echo PPE-IMAGE-PAIR-PASS
