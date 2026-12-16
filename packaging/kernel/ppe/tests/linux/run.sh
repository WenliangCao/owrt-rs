#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Input is the original (stock WED), patched Linux tree, not the SDK headers.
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
"$here"/../../stage.sh "$work"
cp "$here"/{Kbuild,driver.h,lab.h,oracle.c,candidate.c,cases.c} "$work/$path/"
make -C "$linux" M="$work/$path" ARCH=arm64 -j"${JOBS:-2}" modules
"$here/boot.sh" "$work/$path/ppe_lab.ko"
