#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Build the optional diagnostic reader against actual product headers, keeping
# the source, binaries and installed packages of each comparison arm intact.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
[[ $# == 3 ]] || { echo 'usage: product-reader.sh C RUST COMPACT' >&2; exit 2; }
for mode in c rust compact; do
    tree=$(realpath "$1")
    shift
    dir=$(realpath "$tree"/build_dir/target-*/linux-mediatek_filogic)
    src=$dir/mt76-2026.03.19~39c960c3
    copy=$out/$mode
    mkdir "$copy"
    cp "$src"/*.{h,c} "$src/Makefile" "$copy/"
    inc=$(realpath "$tree"/staging_dir/target-*/usr/include)
    tool=$(realpath "$tree"/staging_dir/toolchain-*/bin)
    flags="-I$copy -I$inc/mac80211-backport/uapi -I$inc/mac80211-backport -I$inc/mac80211/uapi -I$inc/mac80211"
    flags+=" -include backport/autoconf.h -include backport/backport.h -DCONFIG_MAC80211_MESH -DCONFIG_MT798X_WMAC"
    for pass in plain diagnostic; do
        if [[ $pass == diagnostic ]]; then
            "$here/apply-diagnostic.sh" "$copy" "$copy"
        fi
        PATH="$tool:$PATH" STAGING_DIR="${inc%/usr/include}" make -s -j"${JOBS:-3}" -C "$dir/linux-6.12.112" \
            ARCH=arm64 CROSS_COMPILE=aarch64-openwrt-linux-musl- M="$copy" NOSTDINC_FLAGS="$flags" \
            KBUILD_EXTRA_SYMBOLS="$dir/symvers/mac80211.symvers" modules
        cp "$copy/mt76.ko" "$out/$mode-$pass.ko"
    done
    nm "$copy/mt76.ko" >"$out/symbols"
    grep -w mt76_rx_memory_read "$out/symbols"
    # Compare exported names and license/namespace against the packaged build.
    for file in "$dir/symvers/mt76.symvers" "$copy/Module.symvers"; do
        awk '$3 ~ /\/mt76$/ {print $1, $2, $4, $5}' "$file" | sort >"$out/${file##*/}.exports"
    done
    test -s "$out/Module.symvers.exports"
    cmp "$out/mt76.symvers.exports" "$out/Module.symvers.exports"
    size "$out/$mode-"{plain,diagnostic}.ko
done
echo WED-READER-PASS
