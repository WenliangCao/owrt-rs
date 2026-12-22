#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
repo=$(realpath "${1:?repository}"); tmp=$(realpath "${2:?private runner directory}")
w=$tmp/ppe-release-abi; mkdir -m700 "$w"; cd "$w"
origin=https://downloads.openwrt.org/releases/25.12.7/targets/mediatek/filogic
sdk=openwrt-sdk-25.12.7-mediatek-filogic_gcc-14.3.0_musl.Linux-x86_64
img=openwrt-25.12.7-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin
for item in "$sdk.tar.zst" "$img"; do curl -fsSL --retry 3 "$origin/$item" -o "$item"; done
printf '%s  %s\n' de190954b4beff475f1b1a4dcd076ad55612a66ab3db4e01abada876ef8348bb "$sdk.tar.zst" \
    1d09340f9311d2b689733c04cb917d8e4934a4ff0dc40f24ed99f4a6e9d30f1a "$img" | sha256sum --strict -c -
tar --zstd -xf "$sdk.tar.zst"
export STAGING_DIR=$w/$sdk/staging_dir
toolchain=("$STAGING_DIR"/toolchain-*/bin/aarch64-openwrt-linux-musl-gcc)
linux=("$w/$sdk"/build_dir/target-*/linux-mediatek_filogic/linux-6.12.122)
[[ ${#linux[@]} == 1 && ${#toolchain[@]} == 1 && -x ${toolchain[0]} && -s ${linux[0]}/Module.symvers ]]
export CROSS_COMPILE=${toolchain[0]%gcc} PPE_LINUX=${linux[0]} PPE_IMAGE=$w/$img PPE_RELEASE7_NORMAL=1
"$repo/packaging/kernel/ppe/tests/linux/run.sh" "$tmp/ppe-source/linux"
