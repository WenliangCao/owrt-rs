#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
guest=$(realpath "${1:?ARM64 QEMU guest kernel}")
linux=$(realpath "${2:?installed candidate Linux source}")
if [ "$#" -ge 3 ]; then mt=$(realpath "$3"); fi
cd "$(dirname "$0")"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
mtk=$linux/drivers/net/ethernet/mediatek
cp "$mtk"/*.h "$mtk/mtk_wed_ops.c" mock.c "$out/"
cp -R "$mtk/wed_rs" "$out/"
# Use the guest's unmodified OpenWrt reference, never the candidate.
ref=$guest/drivers/net/ethernet/mediatek/mtk_wed.c
echo "54e78000e22ef94cfa0ff213d87679761cebf6e2905cf7f725e2ae77fe38680b  $ref" | sha256sum -c -
{
    sed -n '/^struct mtk_wed_flow_block_priv {/,/^};/p' "$ref"
    echo 'static void'
    sed -n '/^mtk_wed_ppe_check(/,/^}/p' "$ref"
    for name in setup_tc_block_cb setup_tc_block setup_tc; do
        echo 'static int'
        sed -n "/^mtk_wed_$name(/,/^}/p" "$ref"
    done
} > "$out/reference.h"
# The tiny virt kernel has no pin controller or device::pins.
sed -n '/^static void mtk_pending_work(/,/^}/p' "$mtk/mtk_eth_soc.c" |
    sed '/if (eth->dev->pins)/,/default_state);/d' > "$out/worker.h"
mkdir -p "$out/linux/soc/mediatek"
cp "$linux"/include/linux/soc/mediatek/*wed*.h "$out/linux/soc/mediatek/"
cat >"$out/Makefile" <<'RULES'
ccflags-y += -I$(src) -DCONFIG_NET_MEDIATEK_SOC_WED=1 -Werror -include $(src)/linux/soc/mediatek/mtk_wed.h
obj-m := wed_life.o
wed_life-y := mock.o mtk_wed_ops.o wed_rs/access.o wed_rs/dma/bridge.o wed_rs/hw/bridge.o wed_rs/wo/bridge.o wed_rs/debug/bridge.o wed_rs/core.o
ldflags-y += --wrap=wed_rs_hw_enable_pcie --wrap=wed_dma_dlm --wrap=wed_linux_wo_init --wrap=wed_linux_wo_deinit --wrap=wed_linux_wo_stop_cpu --wrap=wed_linux_send
include $(src)/wed_rs/wed.mk
RULES
if [ "$#" -ge 3 ]; then
    cp -R "$mt" "$out/mt76"
    for patch in ../../mt76/920-*.patch ../../mt76/921-*.patch; do
        patch --quiet --batch --fuzz=0 -d "$out/mt76" -p1 < "$patch"
    done
    sed -n '/^int mt7915_mmio_wed_init(/,/^}/p' "$out/mt76/mt7915/mmio.c" \
        | sed '1s/^/static /' > "$out/probe.h"
    grep -E '^#define MT7915_(HW_TOKEN_SIZE|TOKEN_SIZE|WED_RX_TOKEN_SIZE)[[:space:]]' \
        "$out/mt76/mt7915/mt7915.h" > "$out/capacity.h"
    cp radio.c "$out/wed_radio.c"
    echo 'obj-m += wed_radio.o' >> "$out/Makefile"
fi
version=$(cargo -V)
printf '%s\n' "$version"
case $version in *huacnlee/cargo*) ;; *) exit 1 ;; esac
# shellcheck source=/dev/null
. ../qemu/rust.sh
flags=$(wed_guest_flags "$guest")
printf 'wed_rustc += %s\n' "$flags" >> "$out/Makefile"
make -C "$guest" ARCH=arm64 W=1 M="$out" modules
wed_check_rust_object "$guest" "$out/wed_rs/core.o"
cc -O2 -Wall -Werror -static init.c -o "$out/init"
../qemu/boot.sh "$guest" "$out/wed_life.ko" "$out/init" WED-LIFE-PASS
if [ "$#" -ge 3 ]; then
    cc -O2 -Wall -Werror -static reload.c -o "$out/init"
    ../qemu/boot.sh "$guest" "$out/wed_life.ko" "$out/init" WED-RELOAD-PASS "$out/wed_radio.ko"
fi
