#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Compare the entire Ethernet composite, not just the Rust core. SDK
# external-object mode is for inspection; it does not produce a product kmod.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
linux=$(realpath "${PPE_LINUX:?prepared Filogic Linux headers}")
src=$(realpath "${1:?original or WED-staged, OpenWrt-patched Linux tree}")
path=drivers/net/ethernet/mediatek
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cross=${CROSS_COMPILE:?Filogic SDK compiler prefix}
cmp "$linux/include/linux/soc/mediatek/mtk_wed.h" "$src/include/linux/soc/mediatek/mtk_wed.h"
args=()
if [[ -d $src/$path/wed_rs ]]; then
    cmp "$linux/include/linux/soc/mediatek/wed_profile.h" "$src/include/linux/soc/mediatek/wed_profile.h"
    if [[ -n ${PPE_SYSROOT:-} ]]; then
        # The same rustc and target as wed.mk; add only its isolated sysroot.
        flags="rustc --sysroot=$PPE_SYSROOT --edition=2024 --crate-name=mtk_wed_rs --crate-type=lib"
        flags+=" --target=aarch64-unknown-none-softfloat --emit=obj -Dwarnings -Cpanic=abort -Copt-level=2"
        flags+=" -Cforce-frame-pointers=yes -Cforce-unwind-tables=no -Cno-redzone=yes -Crelocation-model=static"
        if grep -qx CONFIG_DEBUG_FS=y "$linux/.config"; then flags+=" --cfg wed_debugfs"; fi
        args+=("wed_rustc=$flags")
    fi
fi
for mode in c rust; do
    tree=$work/$mode
    m=$tree/$path
    mkdir -p "$m" "$tree/include/linux/soc/mediatek"
    cp "$src/$path"/*.{c,h} "$src/$path/Makefile" "$m/"
    cp "$src/include/linux/soc/mediatek/mtk_wed.h" "$tree/include/linux/soc/mediatek/"
    if [[ -d $src/$path/wed_rs ]]; then
        mkdir "$m/wed_rs"
        (cd "$src/$path"; tar cf - --exclude='*.o' --exclude='*.cmd' wed_rs) | tar xf - -C "$m"
    fi
    "$here/../stage.sh" "$tree"
    make -C "$linux" M="$m" ARCH=arm64 -j"${JOBS:-2}" CONFIG_NET_MEDIATEK_SOC=m \
        OWRT_PPE="$mode" "${args[@]}" mtk_eth.o mtk_wed_ops.o
    "${cross}ld" -r "$m/mtk_eth.o" "$m/mtk_wed_ops.o" -o "$tree/eth.o"
    "${cross}nm" -u "$tree/eth.o" >"$tree/imports"
    if grep -E '(ppe_|wed_|__rust|rust_eh|panic_bounds)' "$tree/imports"; then exit 1; fi
    "${cross}nm" --defined-only "$tree/eth.o" >"$tree/exports"
    for entry in mtk_ppe_init mtk_ppe_start mtk_ppe_stop mtk_ppe_prepare_reset mtk_ppe_update_mtu \
        mtk_ppe_deinit mtk_eth_setup_tc mtk_eth_offload_init mtk_flow_offload_cmd __mtk_ppe_check_skb; do
        [[ $(grep -c " T $entry$" "$tree/exports") == 1 ]]
    done
    echo "$mode"
    "${cross}size" "$tree/eth.o"
    if [[ $mode == c ]]; then
        grep -q ' T mtk_foe_entry_commit$' "$tree/exports"
        if grep -q ' T owrt_ppe_' "$tree/exports"; then exit 1; fi
        "${cross}size" "$m"/mtk_ppe*.o
    else
        grep -q ' T owrt_ppe_command$' "$tree/exports"
        if grep -q ' T mtk_foe_entry_commit$' "$tree/exports"; then exit 1; fi
        "${cross}size" "$m"/ppe_rs/*.o
        "${cross}objdump" -d "$m/ppe_rs/core.o" >"$tree/disassembly"
        if grep -E '([[:space:],])(q|d|s|v|h|b)[0-9]+([.,}]|$)' "$tree/disassembly"; then
            echo "unexpected SIMD/FP register in kernel code" >&2
            exit 1
        fi
    fi
done
echo PPE-OBJECTS-PASS
