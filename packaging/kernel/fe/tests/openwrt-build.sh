#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Adapted from owrt-rs 8fdf0be15f53, packaging/kernel/ppe/tests;
# Paired FE builds select the same PPE/WED providers in both arms.
# Narrow, offline OpenWrt build. No rootfs, signing, flashing or running modules.
set -euo pipefail
export LC_ALL=C XZ_DEFAULTS=-T1
here=$(cd "$(dirname "$0")" && pwd)
if (( $# < 3 )); then
    echo "usage: $0 ARCHIVE_DIR NEW_TREE c|rust [--sdk-config [--ppe|--wed|--stack PROVIDER_DIR]]" >&2
    exit 2
fi
if [[ $3 == rust || ${4:-} == --sdk-config ]]; then
    # Match the executables Kbuild actually finds, not an unrelated CARGO.
    CARGO=$(command -v cargo) RUSTC=$(command -v rustc) \
        sh "$here/../../../../tools/toolchain_identity.sh"
fi
inputs=$(realpath "$1")
sdk=$(realpath "${SDK:?point SDK at a disposable official Filogic SDK copy}")
host=$sdk/staging_dir/host
tc=toolchain-aarch64_cortex-a53_gcc-14.3.0_musl
cross=$sdk/staging_dir/$tc/bin/aarch64-openwrt-linux-musl-
[[ $("${cross}gcc" -dumpfullversion) == 14.3.0 ]]
jobs=${JOBS:-2}
[[ $jobs =~ ^[1-9][0-9]*$ ]]

profile=$3
# mac80211 declares both Broadcom downloads even when unused.
archives=$(cat <<'SHA'
164dc9d1f6c93c61a15e1f071c48379b467f2b17c469cce7223471968208ed03  linux-6.12.112.tar.xz
ca3666d1b89a0399747fb9b9fd7b0a4d0a1568548198d800acaf7ca0e8659979  backports-6.18.55.tar.zst
7a9f8ea21eee5324e6638ace627dd305b3650ae6ca86109317d9ee83702140eb  mt76-2026.03.19~39c960c3.tar.zst
b45c72c26961fa6eafc14f73693c2fe463912c4cb0488ccea232d61b425c60d5  libnl-tiny-2025.12.02~40493a65.tar.zst
a9f4e276a4d8d3a1cd0f2eb87080ae89b77f0a7140f06d4e9e2135fc44fdd533  broadcom-wl-4.150.10.5.tar.bz2
f1e7067aac5b62b67b8b6e4c517990277804339ac16065eb13c731ff909ae46f  broadcom-wl-5.100.138.tar.bz2
SHA
)
(cd "$inputs" && sha256sum --strict -c - <<<"$archives")
"$here/../openwrt/prepare.sh" "$inputs/openwrt-981c978e.tar.gz" "$2" "$profile" "${@:4}"
tree=$(realpath "$2")
unset SDK IB ARCH CROSS_COMPILE STAGING_DIR
export SOURCE_DATE_EPOCH=1792273538
board=target/linux/mediatek
kdir=$tree/build_dir/target-aarch64_cortex-a53_musl/linux-mediatek_filogic
linux=$kdir/linux-6.12.112
# OpenWrt's SDK compiler searches the target staging include directory.
# Create the normal empty layout before Kbuild; Btrfs checks missing dirs.
mkdir -p "$tree/dl" "$tree/staging_dir/host/share" \
    "$tree/staging_dir/target-aarch64_cortex-a53_musl/stamp" \
    "$tree/staging_dir/target-aarch64_cortex-a53_musl/usr/include"
while read -r _ filename; do
    ln -s "$inputs/$filename" "$tree/dl/"
done <<<"$archives"
ln -s "$sdk/staging_dir/$tc" "$tree/staging_dir/$tc"
for tool in bison flex m4; do
    ln -s "$(command -v "$tool")" "$tree/staging_dir/host/bin/$tool"
done
ln -s "${BISON_PKGDATADIR:-/usr/share/bison}" "$tree/staging_dir/host/share/bison"

pkg_make() {
    local dir=$1
    shift
    PATH="$tree/staging_dir/host/bin:$host/bin:$PATH" \
        make -C "$tree/$dir" TOPDIR="$tree" OPENWRT_BUILD=1 STAGING_DIR_HOST="$host" "$@"
}

# Drive the original board rules, rather than recreating the patch order or
# passing OWRT_FE ourselves. .modules builds Image, DTs and in-tree modules.
board_make() {
    make -C "$tree/$board" TOPDIR="$tree" OPENWRT_BUILD=1 TARGET_BUILD=1 -j"$jobs" "$@"
}
board_make prepare
# The raw .config.set can request an option that Kconfig subsequently
# removes because another module is missing. Check the resolved profile.
board_make -f Makefile -f - fe-config <<'MAKE'
.PHONY: fe-config
fe-config: $(STAMP_CONFIGURED)
	+$(KERNEL_MAKE) olddefconfig
MAKE
python3 -B "$here/openwrt-check.py" --config "$linux"
cp "$linux/.vermagic" "$tree/first.vermagic"
board_make "$linux/.modules"
cmp "$tree/first.vermagic" "$linux/.vermagic"
# The optional factory initramfs needs a real populated rootfs. Request
# only the normal sysupgrade kernel lane; leave both .config files alone.
board_make CONFIG_TARGET_ROOTFS_INITRAMFS= "$linux/.image"
cmp "$tree/first.vermagic" "$linux/.vermagic"

pkg_make "$board/image" CONFIG_TARGET_ROOTFS_INITRAMFS= "$kdir/xiaomi_mi-router-ax3000t-kernel.bin"
pkg_make package/kernel/linux compile
pkg_make package/kernel/gpio-button-hotplug compile
# The mt76 recipe also compiles its user-space tool. Stage the actual
# libnl-tiny headers/library, without claiming a whole user-space rebuild.
unset CPATH LIBRARY_PATH
pkg_make package/libs/libnl-tiny -f Makefile -f - local-headers <<'MAKE'
.PHONY: local-headers
local-headers: $(STAMP_INSTALLED)
MAKE
pkg_make package/kernel/mac80211 -j"$jobs" compile
pkg_make package/kernel/mt76 -j"$jobs" compile
if [[ -f $tree/$board/owrt-stack/wed/mt76.sha256 ]]; then
    # Match the 17 radio inputs after the locked OpenWrt series, 910 and
    # #84's four default patches; the optional 922 profile is not selected.
    expected=bdf469b1b9fbe3f704a8a3f50cca608d8d6166360ba915fa5b31b43e4711a772
    (
        cd "$kdir/mt76-2026.03.19~39c960c3"
        actual=$(awk '{print $2}' "$tree/$board/owrt-stack/wed/mt76.sha256" |
            xargs sha256sum | sha256sum | cut -d' ' -f1)
        [[ $actual == "$expected" ]] || { echo "unexpected mt76 source" >&2; exit 1; }
        echo "companion mt76 $actual"
    )
fi
"${cross}size" "$linux/vmlinux"
SDK="$sdk" python3 -B "$here/openwrt-check.py" "$tree" "$3"
