#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Input: original OpenWrt-patched tree (stock WED or the pinned WED branch).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
linux=$(realpath "${PPE_LINUX:?prepared Filogic SDK Linux directory}")
src=$(realpath "${1:?pristine OpenWrt-patched Linux tree}")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
path=drivers/net/ethernet/mediatek
mkdir -p "$work/$path" "$work/include/linux/soc/mediatek"
cmp "$linux/include/linux/soc/mediatek/mtk_wed.h" "$src/include/linux/soc/mediatek/mtk_wed.h"
cp "$src/include/linux/soc/mediatek/mtk_wed.h" "$work/include/linux/soc/mediatek/"
cp "$src/$path"/*.{c,h} "$src/$path/Makefile" "$work/$path/"
if [[ -d $src/$path/wed_rs ]]; then
    cmp "$linux/include/linux/soc/mediatek/wed_profile.h" "$src/include/linux/soc/mediatek/wed_profile.h"
    (cd "$src/$path"; tar cf - --exclude='*.o' --exclude='*.cmd' wed_rs) | tar xf - -C "$work/$path"
fi
"$here"/../../stage.sh "$work"
cp "$here"/{Kbuild,driver.h,lab.h,profile.h,oracle.c,candidate.c,cases.c} "$work/$path/"
if [[ ${PPE_RELEASE7_NORMAL:-0} == 1 ]]; then
    [[ ${PPE_SCREEN:-0} != 1 && -z ${2:-} ]]
    echo "a0b78f28dd32e08a50840905a0c61dcad125d5814c2c13d1db35a45c1ef02078  $src/$path/mtk_ppe.c" | sha256sum --strict -c -
elif [[ ${PPE_SCREEN:-0} != 1 ]]; then
    "$here/netfilter.sh" "$src" "$work/$path" "$linux"
fi
if [[ -n ${2:-} ]]; then
    [[ ${PPE_SCREEN:-0} != 1 && ! -d $src/$path/wed_rs ]] || exit 1
    "$here/instrument.sh" "$linux" "$work/$path" "$(realpath "$2")"
fi
make -C "$linux" M="$work/$path" ARCH=arm64 -j"${JOBS:-2}" modules
if [[ -n ${2:-} ]]; then
    "$here/boot.sh" "$work/$path/ppe_lab.ko" "$linux/arch/arm64/boot/Image" diagnostic
else
    "$here/boot.sh" "$work/$path/ppe_lab.ko"
fi
