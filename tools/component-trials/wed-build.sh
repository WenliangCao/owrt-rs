#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Build the #84 Rust WED tree for a router trial. This is the PR's own
# tests/integration/cross.sh limited to the default `rust` profile, with every
# kmod that the v0.4.1 root carries enabled so that the whole /lib/modules of
# the trial image comes from one kernel ABI.
# Usage: wed-build.sh SRC WORK   (SRC = checkout of feat/ax3000t-wed-rust)
set -euo pipefail
src=$(realpath "${1:?checkout of the WED branch}")
work=$(realpath -m "${2:?new work directory}")
here=$src/packaging/kernel/wed/tests/integration
export LC_ALL=C RUSTUP_TOOLCHAIN=1.100.1
[[ $(uname -m) == aarch64 ]]
verify() {
    cargo -V | grep -F huacnlee/cargo
    rustc -V | grep -F 'rustc 1.100.1 '
}
verify
mkdir -m 700 "$work"
"$here/prepare.sh" "$work/pair"
cd "$work"
mkdir dl
tree=$work/rust
cp -a --reflink=auto pair/owrt "$tree"
ln -s "$work/dl" "$tree/dl"
cp "$here/filogic.config" "$tree/.config"
# Package set of v0.4.1 (lib/apk/db/installed) that ships kernel modules or firmware.
for p in cfg80211 crypto-aead crypto-authenc crypto-ccm crypto-cmac crypto-crc32c crypto-ctr \
    crypto-des crypto-gcm crypto-geniv crypto-gf128 crypto-ghash crypto-hash crypto-hmac \
    crypto-hw-safexcel crypto-manager crypto-md5 crypto-null crypto-rng crypto-seqiv crypto-sha1 \
    crypto-sha256 crypto-sha3 crypto-sha512 gpio-button-hotplug hwmon-core i2c-core leds-gpio \
    lib-crc-ccitt lib-crc32c mac80211 mt76-connac mt76-core mt7915e mt7981-firmware nf-conntrack \
    nf-conntrack6 nf-flow nf-log nf-log6 nf-nat nf-reject nf-reject6 nfnetlink nft-core nft-fib \
    nft-nat nft-offload ppp pppoe pppox slhc thermal; do
    echo "CONFIG_PACKAGE_kmod-$p=y" >>"$tree/.config"
done
echo CONFIG_PACKAGE_eip197-mini-firmware=y >>"$tree/.config"
make -C "$tree" defconfig >defconfig.log
"$src/packaging/kernel/wed/openwrt.sh" "$tree" "$work/pair" rust
for goal in tools/install toolchain/install target/linux/compile package/kernel/mt76/compile \
        package/compile package/install target/install; do
    verify
    echo "$(date -u +%FT%TZ) $goal"
    make -C "$tree" -j"${JOBS:-4}" "$goal" V=s >"rust-${goal//\//-}.log" 2>&1 || {
        tail -60 "rust-${goal//\//-}.log" >&2
        exit 1
    }
done
verify
echo "$(date -u +%FT%TZ) done"
ls -l "$tree"/bin/targets/mediatek/filogic/
