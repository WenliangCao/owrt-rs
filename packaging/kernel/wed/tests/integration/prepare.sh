#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Create a private, reproducible pair of trees. Do not change a release build.
set -euo pipefail
export LC_ALL=C
root=$(realpath "$(dirname "$0")/../..")
work=$(realpath -m "${1:?new output directory}")
mkdir -m 700 "$work"
cd "$work"
dl=${WED_DOWNLOADS:-$work/dl}
mkdir -p "$dl"
fetch() {
    local name=$1 hash=$2 url=$3 dst=$4
    if [[ ! -f $dl/$name ]]; then
        curl -fLsS --retry 3 "$url" -o "$work/$name.part"
        echo "$hash  $work/$name.part" | sha256sum -c -
        mv "$work/$name.part" "$dl/$name"
    fi
    echo "$hash  $dl/$name" | sha256sum -c -
    mkdir "$dst"
    tar -xf "$dl/$name" --strip-components=1 -C "$dst"
}
fetch openwrt.tgz c80b17d67a75b3a647d82187329bfdbf83b237f895d45b2beae3aad8a73f813a \
    https://codeload.github.com/openwrt/openwrt/tar.gz/64900e756efa667774214f9c6b17c113222e01f7 owrt
fetch linux.tar.xz 164dc9d1f6c93c61a15e1f071c48379b467f2b17c469cce7223471968208ed03 \
    https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.12.112.tar.xz linux
fetch mt76.tgz ca24b84b9b419b7aeacb2324ea80be7be0f52ff7cc2e14420b59f5ac853178c0 \
    https://codeload.github.com/openwrt/mt76/tar.gz/39c960c3ada558b4c2e7915772483d3731573d09 mt76
fetch backports.tar.zst ca3666d1b89a0399747fb9b9fd7b0a4d0a1568548198d800acaf7ca0e8659979 \
    https://github.com/openwrt/backports/releases/download/backports-v6.18.55/backports-6.18.55.tar.zst backports
patches() {
    owrt/scripts/patch-kernel.sh "$1" "$2" >>patch.log || { tail -20 patch.log >&2; exit 1; }
}
generic=owrt/target/linux/generic
soc=owrt/target/linux/mediatek
cp -a "$generic/files/." "$soc/files/." "$soc/files-6.12/." linux/
for dir in "$generic"/{backport,pending,hack}-6.12 "$soc/patches-6.12"; do
    patches linux "$dir"
done
# OpenWrt's LZMA Makefiles assume an in-tree build. Only qualify paths.
# shellcheck disable=SC2016 # Kbuild expands srctree.
sed -i 's|-Iinclude/linux|-I$(srctree)/include/linux|g;s|-Ilib/lzma|-I$(srctree)/lib/lzma|g' \
    linux/{lib/lzma,fs/jffs2}/Makefile
patches mt76 owrt/package/kernel/mt76/patches
# The release enables 910. Keep RED and OBSS experiments independent.
patch --batch --fuzz=0 -p1 -d mt76 < "$root"/../mt76/patches/910-*.patch
for dir in build subsys ath ath5k ath9k ath10k ath11k ath12k rt2x00 mt7601u mwl brcm rtl; do
    patches backports "owrt/package/kernel/mac80211/patches/$dir"
done
# Match the header exclusions in mac80211 Build/Prepare, retaining originals.
mkdir excluded
for path in include/linux/{ssb,bcma,cordic.h,crc8.h,eeprom_93cx6.h,wl12xx.h,mhi.h} \
        include/net/{bluetooth,ieee80211.h} backport-include/linux/bcm47xx_nvram.h; do
    if [[ -e backports/$path ]]; then mv "backports/$path" excluded/; fi
done
cp -a --reflink=auto linux candidate
cp -a --reflink=auto mt76 radio
cp -a --reflink=auto backports wireless
owrt/scripts/kconfig.pl + "$generic/config-6.12" "$soc/filogic/config-6.12" > filogic.config
linux/scripts/config --file filogic.config -e RELAY -e NETFILTER -e NETFILTER_ADVANCED -e NETFILTER_INGRESS \
    -e NF_CONNTRACK -e NF_FLOW_TABLE -e NF_TABLES -e NFT_FLOW_OFFLOAD -e NET_CLS_FLOWER \
    -e NET_CLS_ACT -e NET_SCH_INGRESS -e BRIDGE -e KALLSYMS -e IPV6 -e NF_TABLES_INET \
    -e SERIAL_AMBA_PL011 -e SERIAL_AMBA_PL011_CONSOLE -e BLK_DEV_INITRD -d WERROR
for out in c rust; do
    mkdir "$out"
    cp filogic.config "$out/.config"
done
for bp in backports wireless; do
    printf 'CPTCFG_%s\n' CFG80211=m MAC80211=m MAC80211_MESH=y WLAN_VENDOR_MEDIATEK=y > "$bp/.config"
done
