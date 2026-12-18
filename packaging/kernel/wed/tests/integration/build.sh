#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
export LC_ALL=C ARCH=arm64 KBUILD_BUILD_USER=wed KBUILD_BUILD_HOST=oracle
export KBUILD_BUILD_TIMESTAMP='2026-12-15 00:00:00 UTC' KBUILD_BUILD_VERSION=1
root=$(realpath "$(dirname "$0")/../..")
cd "${1:?directory created by prepare.sh}"
shift
[[ $(uname -m) == aarch64 ]]
verify() { cargo -V | grep -F huacnlee/cargo; }
verify
python3 "$root/install.py" --linux candidate --mt76 radio "$@"
for mode in c rust; do
    src=linux bp=$PWD/backports mt=$PWD/mt76
    if [[ $mode == rust ]]; then src=candidate bp=$PWD/wireless mt=$PWD/radio; fi
    out=$PWD/$mode
    verify
    make -C "$src" O="$out" olddefconfig
    for option in NET_MEDIATEK_SOC_WED NET_MEDIATEK_SOC RELAY NF_FLOW_TABLE NET_CLS_FLOWER \
            IPV6 NF_TABLES_INET SERIAL_AMBA_PL011_CONSOLE BLK_DEV_INITRD DEBUG_FS; do
        grep -qx "CONFIG_$option=y" "$out/.config" || { echo "Missing $option" >&2; exit 1; }
    done
    verify
    make -C "$src" O="$out" -j"${JOBS:-3}" Image modules
    make -C "$bp" KLIB_BUILD="$out" KLIB="$out" olddefconfig
    make -C "$bp" KLIB_BUILD="$out" KLIB="$out" -j"${JOBS:-3}" modules
    make -C "$out" M="$mt" KBUILD_EXTRA_SYMBOLS="$bp/Module.symvers" \
        CONFIG_MT76=m CONFIG_MT76_CONNAC_LIB=m CONFIG_MT7915E=m CONFIG_MT798X_WMAC=y \
        NOSTDINC_FLAGS="-I$mt -I$bp/backport-include/uapi -I$bp/backport-include -I$bp/include/uapi -I$bp/include -include backport/autoconf.h -include backport/backport.h -DCONFIG_MT798X_WMAC -DCONFIG_MAC80211_MESH" \
        -j"${JOBS:-3}" modules
    ar t "$out/drivers/net/ethernet/mediatek/built-in.a" > "$out/objects"
    size "$out/vmlinux" "$mt"/{mt76,mt76-connac-lib,mt7915/mt7915e}.ko
done
cmp c/.config rust/.config
cmp backports/.config wireless/.config
grep -q '/wed_rs/core.o$' rust/objects
for file in mtk_wed mtk_wed_mcu mtk_wed_wo mtk_wed_debugfs; do
    grep -q "/$file.o$" c/objects
    if grep -q "/$file.o$" rust/objects; then echo "Unexpected $file" >&2; exit 1; fi
done
