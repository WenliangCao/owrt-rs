#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Check the three OpenWrt builds, including the stripped objects inside the APKs.
set -euo pipefail
export LC_ALL=C
[[ $# == 3 ]] || { echo 'Usage: products.sh C RUST RUST_COMPACT_512_4096' >&2; exit 2; }
root=$(realpath "$(dirname "$0")/../..")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
images=${WED_IMAGES:-$tmp/images}
mkdir "$images"
[[ ${WED_DIAGNOSTIC:-0} =~ ^[01]$ ]]
reader=$tmp/reader
mkdir "$reader"
for mode in c rust compact; do
    tree=$(realpath "$1")
    shift
    (
        cd "$tree"
        dir=$(realpath build_dir/target-*/linux-mediatek_filogic)
        linux=$dir/linux-6.12.112
        mt=$(realpath "$dir"/mt76-2026.03.19~39c960c3)
        magic=$(cat "$linux/.vermagic")
        [[ $magic =~ ^[[:xdigit:]]{32}$ ]]
        echo "$magic" >> "$tmp/abis"
        echo "$mode $magic"
        if [[ $mode == c ]]; then
            cp .config "$tmp/openwrt"
            cp "$linux/.config.modules.save" "$tmp/linux"
        else
            cmp .config "$tmp/openwrt"
            cmp "$linux/.config.modules.save" "$tmp/linux"
        fi
        for option in NET_MEDIATEK_SOC_WED NET_MEDIATEK_SOC MODULE_STRIPPED ARM64_4K_PAGES DEBUG_FS NET_NS; do
            grep -Fxq "CONFIG_$option=y" "$linux/.config.modules.save"
        done
        # Regenerate only the touched files from the C product. Reject stale
        # staging inputs even if the profile and exported names still match.
        for kind in linux mt76; do
            src=$linux
            if [[ $kind == mt76 ]]; then src=$mt; fi
            if [[ $mode == c ]]; then
                (cd "$src" && sha256sum -c --quiet "$root/$kind.sha256")
                mkdir -p "$tmp/c/$kind"
                awk '{print $2}' "$root/$kind.sha256" | tar -C "$src" -cf - -T - |
                    tar -C "$tmp/c/$kind" -xf -
            fi
        done
        if [[ $mode == c ]]; then
            cp "$mt/debugfs.c" "$reader/debugfs.c"
            if [[ ${WED_DIAGNOSTIC:-0} == 1 ]]; then
                patch --batch --reverse --force --fuzz=0 -d "$reader" -p1 < "$root/tests/mt76/diagnostic.patch"
            fi
            (cd "$reader" && echo '4052f573cd8d193d2be0acabfd71dd2de5e40ffa90ec9eb6bebdbab9765b5d10  debugfs.c' | sha256sum -c -)
            if [[ ${WED_DIAGNOSTIC:-0} == 1 ]]; then
                "$root/tests/mt76/apply-diagnostic.sh" "$reader" "$reader"
            fi
        fi
        cmp "$mt/debugfs.c" "$reader/debugfs.c"
        ar t "$linux/drivers/net/ethernet/mediatek/built-in.a" > "$tmp/objects"
        ops=mtk_soc_wed_ops suffix=
        if [[ $mode == c ]]; then
            ! grep -q '/wed_rs/' "$tmp/objects" || exit 1
        else
            suffix=_wed_rs_v2_1536_12288_0
            if [[ $mode == compact ]]; then suffix=_wed_rs_v2_512_4096_1; fi
            ops=mtk_soc_wed_ops$suffix
            grep -q '/wed_rs/core.o$' "$tmp/objects"
            "$root/tests/integration/object.sh" "$linux" "$linux/drivers/net/ethernet/mediatek/wed_rs/core.o"
            for fn in attach start reset_dma; do grep -q " T wed_rs_$fn$" "$linux/System.map"; done
            options=()
            if [[ $mode == compact ]]; then
                options=(--compact --ring 512 --npkt 4096)
                grep -q mt76_wed_direct_rx "$mt/mt76.h"
            elif grep -q mt76_wed_direct_rx "$mt/mt76.h"; then exit 1; fi
            cp -R "$tmp/c" "$tmp/$mode"
            python3 "$root/install.py" --linux "$tmp/$mode/linux" --mt76 "$tmp/$mode/mt76" "${options[@]}"
            "$root/tests/integration/rebuild.sh" "$tmp/$mode/linux" "$tree"
            for kind in linux mt76; do
                src=$linux
                if [[ $kind == mt76 ]]; then src=$mt; fi
                (cd "$tmp/$mode/$kind" && find . -type f -print0 | xargs -0 sha256sum) |
                    (cd "$src" && sha256sum -c --quiet -)
            done
        fi
        for file in mtk_wed mtk_wed_mcu mtk_wed_wo mtk_wed_debugfs; do
            if grep -Fq "/$file.o" "$tmp/objects"; then [[ $mode == c ]]; else [[ $mode != c ]]; fi
        done
        grep -wq "$ops" "$linux/Module.symvers"
        python3 "$root/tests/integration/image.py" "$tree" "$images/$mode" "$ops"
        if [[ $mode != c ]]; then
            cmp "$images/c/packages" "$images/$mode/packages"
            cmp "$images/c/fdt-1" "$images/$mode/fdt-1"
            for path in bin/busybox lib/firmware/mediatek usr/lib usr/sbin/nft lib/libc.so lib/libgcc_s.so.1; do
                diff -qr --no-dereference "$images/c/fs/$path" "$images/$mode/fs/$path"
            done
        fi
        loaded=0
        for ko in "$dir"/{mt76-*,mac80211-regular/backports-*,packages}/ipkg-*/kmod-*/lib/modules/6.12.112/*.ko; do
            case ${ko##*/} in
                compat.ko|cfg80211.ko|mac80211.ko|mt76.ko|mt76-connac-lib.ko|mt7915e.ko|\
                libcrc32c.ko|nfnetlink.ko|nf_defrag_ipv[46].ko|nf_conntrack.ko|nf_nat.ko|\
                nf_tables.ko|nf_flow_table.ko|nf_flow_table_inet.ko|nft_flow_offload.ko) ;;
                *) continue ;;
            esac
            cmp "$ko" "$images/$mode/fs/lib/modules/6.12.112/${ko##*/}"
            pkg=${ko%/lib/modules/*}
            pkg=${pkg##*/kmod-}
            staging_dir/host/bin/apk adbdump bin/targets/mediatek/filogic/packages/kmod-"$pkg"-*.apk > "$tmp/meta"
            grep -Fxq "    - kernel=6.12.112~$magic-r1" "$tmp/meta"
            hash=$(sha256sum "$ko" | cut -d' ' -f1)
            awk -v name="${ko##*/}" -v hash="$hash" '
                $2 == "name:" { found = ($3 == name) }
                found && $1 == "hash:" && $2 == hash { ok++ }
                END { exit ok != 1 }' "$tmp/meta"
            case $pkg in
                mt76-core|mt76-connac|mt7915e) nm "$ko" > "$tmp/$pkg" ;;
            esac
            ((++loaded))
            echo "$hash ${ko##*/}"
        done
        [[ $loaded == 16 ]]
        grep -q " U $ops$" "$tmp/mt7915e"
        for symbol in mt76_tx mt76_alloc_device; do
            grep -q " [tT] $symbol$suffix$" "$tmp/mt76-core"
            grep -q " U $symbol$suffix$" "$tmp/mt7915e"
        done
        grep -q " U mt76_tx$suffix$" "$tmp/mt76-connac"
        size "$dir/vmlinux.debug" "$mt"/{mt76,mt76-connac-lib,mt7915/mt7915e}.ko
    )
done
[[ $(sort -u "$tmp/abis" | wc -l) == 3 ]]
echo WED-PRODUCTS-PASS
