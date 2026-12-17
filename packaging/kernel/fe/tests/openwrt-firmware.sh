#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# The two board firmware packages are not kernel modules. Use their
# unmodified OpenWrt install rules, outside both source-build arms.
set -euo pipefail
export LC_ALL=C XZ_DEFAULTS=-T1
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# != 3 && ($# != 4 || $4 != --sdk-config) ]]; then
    echo "usage: $0 openwrt-981c978e.tar.gz linux-firmware-20260221.tar.xz NEW_TREE [--sdk-config]" >&2
    exit 2
fi
fw=$(realpath -e "$2")
sdk=$(realpath -e "${SDK:?disposable Filogic SDK}")
tc=toolchain-aarch64_cortex-a53_gcc-14.3.0_musl
host=$sdk/staging_dir/host
printf '%s  %s\n' bd19acc4c1a02548e09d3df67f987fe6e378df735bab138c1d9e917962056d94 "$fw" |
    sha256sum --strict -c -
"$here/../openwrt/prepare.sh" "$1" "$3" c "${@:4}"
tree=$(realpath -e "$3")
unset SDK IB ARCH CROSS_COMPILE STAGING_DIR
export SOURCE_DATE_EPOCH=1792273538
mkdir -p "$tree/dl" "$tree/staging_dir/target-aarch64_cortex-a53_musl/stamp"
ln -s "$fw" "$tree/dl/linux-firmware-20260221.tar.xz"
ln -s "$sdk/staging_dir/$tc" "$tree/staging_dir/$tc"

# Both packages contain prebuilt firmware, not target code. Avoid materializing
# the rest of the 1.7 GiB all-device archive. Keep the upstream version,
# install rules, permissions, package lists and APK generation unchanged.
unpack='tar -xJf "$(DL_DIR)/linux-firmware-20260221.tar.xz" -C "$(PKG_BUILD_DIR)" --strip-components=1'
for f in LICENCE.mediatek WHENCE mediatek/mt7981_wo.bin inside-secure/eip197_minifw/{ifpp,ipue}.bin; do
    unpack+=" linux-firmware-20260221/$f"
done
PATH="$tree/staging_dir/host/bin:$host/bin:$PATH" \
    make -C "$tree/package/firmware/linux-firmware" TOPDIR="$tree" OPENWRT_BUILD=1 \
    STAGING_DIR_HOST="$host" "PKG_UNPACK=$unpack" compile
SDK="$sdk" python3 -B "$here/openwrt-check.py" --firmware "$tree"
