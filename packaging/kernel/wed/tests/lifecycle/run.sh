#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
guest=$(realpath "${1:?ARM64 QEMU guest kernel}")
linux=$(realpath "${2:?installed candidate Linux source}")
cd "$(dirname "$0")"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
mtk=$linux/drivers/net/ethernet/mediatek
cp "$mtk"/*.h "$mtk/mtk_wed_ops.c" mock.c "$out/"
cp -R "$mtk/wed_rs" "$out/"
mkdir -p "$out/linux/soc/mediatek"
cp "$linux"/include/linux/soc/mediatek/*wed*.h "$out/linux/soc/mediatek/"
cat >"$out/Makefile" <<'RULES'
ccflags-y += -I$(src) -DCONFIG_NET_MEDIATEK_SOC_WED=1 -Werror -include $(src)/linux/soc/mediatek/mtk_wed.h
obj-m := wed_life.o
wed_life-y := mock.o mtk_wed_ops.o wed_rs/access.o wed_rs/dma/bridge.o wed_rs/hw/bridge.o wed_rs/wo/bridge.o wed_rs/debug/bridge.o wed_rs/core.o
ldflags-y += --wrap=wed_dma_dlm --wrap=wed_linux_wo_init --wrap=wed_linux_wo_deinit --wrap=wed_linux_wo_stop_cpu --wrap=wed_linux_send
include $(src)/wed_rs/wed.mk
RULES
version=$(cargo -V)
printf '%s\n' "$version"
case $version in *huacnlee/cargo*) ;; *) exit 1 ;; esac
make -C "$guest" ARCH=arm64 W=1 M="$out" modules
cc -O2 -Wall -Werror -static init.c -o "$out/init"
../qemu/boot.sh "$guest" "$out/wed_life.ko" "$out/init" WED-LIFE-PASS
