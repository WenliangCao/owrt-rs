#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Run once for each fresh OpenWrt-patched source profile: stock, pre-staged
# WED, pre-staged PPE, and WED then PPE. This is not a firmware/module build.
set -euo pipefail
export LC_ALL=C
here=$(cd "$(dirname "$0")" && pwd)
if (($# != 1)); then
    echo "usage: FE_LINUX=prepared-kbuild-tree FE_SYSROOT=softfloat-sysroot CROSS_COMPILE=sdk-prefix $0 SOURCE-TREE" >&2
    exit 2
fi
linux=$(realpath -e "${FE_LINUX:?prepared Filogic Linux headers}")
src=$(realpath -e "$1")
sysroot=$(realpath -e "${FE_SYSROOT:?isolated softfloat Rust sysroot}")
path=drivers/net/ethernet/mediatek
public=include/linux/soc/mediatek
cross=${CROSS_COMPILE:?Filogic SDK compiler prefix}
[[ -f $linux/.config && -f $linux/scripts/checkstack.pl && -d $src/$path && ! -e $src/$path/fe_rs ]]
grep -qx 'CONFIG_NET_MEDIATEK_SOC_WED=y' "$linux/.config"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cmp "$linux/$public/mtk_wed.h" "$src/$public/mtk_wed.h"
args=("FE_SYSROOT=$sysroot")
profile=stock
if [[ -d $src/$path/wed_rs ]]; then
    profile=wed
    cmp "$linux/$public/wed_profile.h" "$src/$public/wed_profile.h"
    # Same command as wed.mk, plus the same isolated softfloat sysroot as FE.
    printf -v quoted '%q' "$sysroot"
    flags="rustc --sysroot=$quoted --edition=2024 --crate-name=mtk_wed_rs --crate-type=lib"
    flags+=" --target=aarch64-unknown-none-softfloat --emit=obj -Dwarnings -Cpanic=abort -Copt-level=2"
    flags+=" -Cforce-frame-pointers=yes -Cforce-unwind-tables=no -Cno-redzone=yes -Crelocation-model=static"
    if grep -qx 'CONFIG_DEBUG_FS=y' "$linux/.config"; then flags+=" --cfg wed_debugfs"; fi
    args+=("wed_rustc=$flags")
fi
if [[ -d $src/$path/ppe_rs ]]; then
    profile=${profile/stock/}
    profile=${profile:+$profile-}ppe
    args+=(OWRT_PPE=rust "PPE_SYSROOT=$sysroot")
fi
build() {
    make -C "$linux" M="$m" ARCH=arm64 -j"${JOBS:-2}"         CONFIG_NET_MEDIATEK_SOC=m OWRT_FE="$mode" "${args[@]}" "$@"
}
for mode in c rust; do
    tree=$work/$mode
    m=$tree/$path
    mkdir -p "$m" "$tree/$public"
    cp "$src/$path"/*.{c,h} "$src/$path/Makefile" "$m/"
    cp "$src/$public/mtk_wed.h" "$tree/$public/"
    if [[ -d $src/$path/wed_rs ]]; then
        cp "$src/$public/wed_profile.h" "$tree/$public/"
    fi
    for dir in wed_rs ppe_rs; do
        if [[ -d $src/$path/$dir ]]; then
            # Copy the pre-staged sources without transforming them; discard
            # derived objects and Kbuild reuse records to force a fresh link.
            (cd "$src/$path"; tar cf - --exclude='*.o' --exclude='*.cmd' \
                --exclude='*.o.*' --exclude='*.mod' --exclude='*.d' "$dir") |
                tar xf - -C "$m"
        fi
    done
    "$here/../stage.sh" "$tree"
    if [[ $mode == rust && -f $m/mtk_wed_fe.c ]]; then
        python3 -B "$here/wed-lifetime.py" "$m/mtk_wed_fe.c"
    fi
    build mtk_eth.o mtk_wed_ops.o
    "${cross}ld" -r "$m/mtk_eth.o" "$m/mtk_wed_ops.o" -o "$tree/eth.o"
    "${cross}nm" -u "$tree/eth.o" > "$tree/imports"
    if grep -E '[[:space:]](fe_os_|owrt_fe_|ppe_os_|owrt_ppe_|wed_os_|owrt_wed_|__rust|rust_eh|_R[NvIC]|panic_)' "$tree/imports"; then
        echo "unresolved implementation or Rust runtime import" >&2
        exit 1
    fi
    # mtk_pcs_* and other separately linked Linux drivers are legitimate.
    # Rust must not introduce any new unresolved MediaTek implementation name.
    awk '$NF ~ /^mtk_/ {print $NF}' "$tree/imports" | sort -u > "$tree/mtk-imports"
    if [[ $mode == rust ]]; then
        comm -13 "$work/c/mtk-imports" "$tree/mtk-imports" > "$tree/unexpected-mtk"
        if [[ -s $tree/unexpected-mtk ]]; then
            cat "$tree/unexpected-mtk" >&2
            exit 1
        fi
    fi
    "${cross}nm" --defined-only "$tree/eth.o" > "$tree/exports"
    kind=t
    [[ $mode == c ]] || kind=T
    for entry in mtk_probe mtk_napi_tx; do
        [[ $(grep -c " $kind $entry$" "$tree/exports") == 1 ]]
        [[ $(grep -Ec " [Tt] $entry$" "$tree/exports") == 1 ]]
    done
    if [[ $mode == c ]]; then
        [[ -s $m/mtk_eth_soc.o && ! -e $m/fe_rs/core.o ]]
        if grep -Eq ' T (fe_os_|owrt_fe_)' "$tree/exports"; then exit 1; fi
    else
        [[ ! -e $m/mtk_eth_soc.o ]]
        for part in core ops control hw irq probe tx rx dma link stats table; do
            [[ -s $m/fe_rs/$part.o ]]
        done
        provider=$m/mtk_ppe.o
        if [[ -d $m/ppe_rs ]]; then provider=$m/ppe_rs/bridge.o; fi
        "${cross}nm" -u "$provider" >"$tree/table-imports"
        grep -q ' U fe_ppe_table_alloc$' "$tree/table-imports"
        if grep -q ' U dmam_alloc_attrs$' "$tree/table-imports"; then exit 1; fi
        "$here/audit.sh" "$linux" "$m" "$tree"
        # Save an exact object+command checkpoint. A blocked Rust compiler,
        # relocatable link or import gate must not replace either artifact.
        obj=$m/fe_rs/core.o
        cmd=$m/fe_rs/.core.o.cmd
        script=$m/fe_rs/sections.lds
        cp "$script" "$tree/sections.orig"
        sha256sum "$obj" "$cmd" > "$tree/previous"
        reject() {
            local reason=$1 diagnostic=$2
            shift 2
            if build "$@" fe_rs/core.o >"$tree/$reason.log" 2>&1 ||
               ! grep -Fq "$diagnostic" "$tree/$reason.log"; then
                cat "$tree/$reason.log" >&2
                return 1
            fi
            sha256sum --quiet -c "$tree/previous"
        }
        reject rustc E0463 "FE_SYSROOT=$tree/not-a-sysroot"
        printf '\nSECTIONS { bad = ; }\n' >> "$script"
        reject ld 'syntax error'
        cp "$tree/sections.orig" "$script"
        printf '\nEXTERN(unexpected_fe_import)\n' >> "$script"
        reject imports unexpected_fe_import
        cp "$tree/sections.orig" "$script"
        build fe_rs/core.o
        sha256sum --quiet -c "$tree/previous"
        echo FE-KBUILD-RECOVERY-PASS
    fi
    if [[ -d $m/ppe_rs ]]; then
        grep -q ' T owrt_ppe_command$' "$tree/exports"
        if grep -q ' T mtk_foe_entry_commit$' "$tree/exports"; then exit 1; fi
    else
        grep -q ' T mtk_foe_entry_commit$' "$tree/exports"
    fi
    printf 'FE-OBJECT profile=%s mode=%s\n' "$profile" "$mode"
    "${cross}size" "$tree/eth.o"
done
printf 'FE-OBJECTS-PASS profile=%s\n' "$profile"
