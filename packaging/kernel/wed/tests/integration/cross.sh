#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Oracle ARM64, one fresh tree per variant. Never install a package on the host.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
pair=$(realpath "${1:?prepared directory}")
work=$(realpath -m "${2:?new output directory}")
export LC_ALL=C RUSTUP_TOOLCHAIN=1.100.1
[[ $(uname -m) == aarch64 ]]
verify() {
    cargo -V | grep -F huacnlee/cargo
    rustc -V | grep -F 'rustc 1.100.1 '
}
verify
shift 2
stage_only=0
export WED_DIAGNOSTIC=0
for option in "$@"; do
    case $option in
        --stage-only) stage_only=1 ;;
        --diagnostic) WED_DIAGNOSTIC=1 ;;
        *) echo "unknown build option $option" >&2; exit 2 ;;
    esac
done
mkdir -m 700 "$work"
cd "$work"
mkdir dl
for mode in c rust compact; do
    cp -a --reflink=auto "$pair/owrt" "$mode"
    ln -s "$work/dl" "$mode/dl"
    cp "$here/filogic.config" "$mode/.config"
    make -C "$mode" defconfig
    options=("$mode")
    if [[ $mode == compact ]]; then options=(rust --compact --ring 512 --npkt 4096); fi
    "$here/../../openwrt.sh" "$mode" "$pair" "${options[@]}"
    # This debugfs-only change has no effect on the kernel or mt76 ABI.
    if (( WED_DIAGNOSTIC )); then
        cp "$here/../mt76/diagnostic.patch" "$mode/package/kernel/mt76/patches/924-wed-rx-memory.patch"
    fi
done
if (( stage_only )); then exit 0; fi
for mode in c rust compact; do
    tree=$(realpath "$mode")
    for goal in tools/install toolchain/install target/linux/compile package/kernel/mt76/compile package/compile package/install target/install; do
        verify
        make -C "$tree" -j"${JOBS:-3}" "$goal" V=s >"$mode-${goal//\//-}.log" 2>&1 || {
            tail -60 "$mode-${goal//\//-}.log" >&2
            exit 1
        }
    done
done
verify
WED_IDENTITIES="$work/identities" "$here/product-boot.sh" c rust compact
