#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Stage one immutable driver/config pair in a fresh, private AX3000T buildroot.
# Usage: openwrt.sh BUILDROOT PREPARED_PAIR (c | rust [install.py options])
set -euo pipefail
export LC_ALL=C
root=$(realpath "$(dirname "$0")")
pair=$(realpath "${2:?directory from tests/integration/prepare.sh}")
cd "${1:?disposable OpenWrt 25.12.6 tree after make defconfig}"
mode=${3:?c or rust}
shift 3
soc=target/linux/mediatek
radio=package/kernel/mt76/patches
check=include/kernel-defaults.mk
# This is deliberately not an installer for a running system, SDK or ImageBuilder.
version=${OWRT_KERNEL_BASE:-25.12.6}
case "$version" in
    25.12.6) suffix= ;;
    25.12.7) suffix=.25.12.7 ;;
    *) echo "Unsupported OpenWrt base: $version" >&2; exit 1 ;;
esac
sha256sum --strict -c "$root/openwrt.$version.sha256"
for option in TARGET_mediatek_filogic_DEVICE_xiaomi_mi-router-ax3000t PACKAGE_kmod-mt7915e \
    PACKAGE_mt7981-wo-firmware PACKAGE_kmod-mt7981-firmware PACKAGE_kmod-nft-offload KERNEL_DEBUG_FS; do
    grep -Fxq "CONFIG_$option=y" .config || { echo "Missing $option" >&2; exit 1; }
done
if compgen -G 'build_dir/target-*/linux-mediatek_filogic/linux-*' >/dev/null ||
    compgen -G "$radio/9*.patch" >/dev/null || [[ -e $soc/patches-6.12/999-wed.patch ]]; then
    echo 'Use a fresh buildroot before kernel preparation' >&2
    exit 1
fi
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
mkdir "$stage/patches"
cp "$root"/../mt76/patches/910-*.patch "$stage/patches/"
case $mode in
    c) [[ $# == 0 ]] ;;
    rust)
        for tree in linux mt76; do
            mkdir "$stage/$tree"
            (cd "$pair/$tree" && sha256sum -c --quiet "$root/$tree$suffix.sha256")
            awk '{print $2}' "$root/$tree$suffix.sha256" | tar -C "$pair/$tree" -cf - -T - |
                tar -C "$stage/$tree" -xf -
        done
        python3 "$root/install.py" --release "$version" --linux "$stage/linux" --mt76 "$stage/mt76" "$@"
        cp "$root"/mt76/*.patch "$stage/patches/"
        if grep -q mt76_wed_direct_rx "$stage/mt76/mt76.h"; then
            cp "$root"/mt76/optional/*.patch "$stage/patches/"
        fi
        # Give APKs an independent kernel ABI even though .config is identical.
        # OpenWrt hashes only y/m config lines. Include the exact overlay too.
        files=$soc/files-6.12
        eth=drivers/net/ethernet/mediatek
        pub=include/linux/soc/mediatek
        [[ ! -e $files/$eth/wed_rs && ! -e $files/$pub/wed_profile.h ]]
        abi=$(cd "$stage" && find linux patches -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum | cut -d' ' -f1)
        grep -Fq 'config.set | LC_ALL=C sort |' "$check"
        mkdir -p "$files/$eth" "$files/$pub"
        cp -R "$stage/linux/$eth/wed_rs" "$files/$eth/"
        cp "$stage/linux/$pub/wed_profile.h" "$files/$pub/"
        python3 "$root/install.py" --release "$version" --print-kernel-patch > "$soc/patches-6.12/999-wed.patch"
        sed -i "/\.vermagic$/s|^\s*grep |\t{ echo WED_RS_$abi; grep |; /\.vermagic$/s/\.config.set |/.config.set; } |/" "$check"
        grep -F "WED_RS_$abi" "$check"
        ;;
    *) exit 2 ;;
esac
# Apply the release AN8855 and console changes before OpenWrt builds the FIT.
patch --batch -F0 -p1 < "$root/board.patch"
cp "$stage"/patches/*.patch "$radio/"
echo "Staged AX3000T $mode"
