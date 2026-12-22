#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Build the Rust kernel OpenWrt tree that the release image takes its kernel,
# modules, host tools and target toolchain from. This is
# packaging/kernel/wed/tests/integration/cross.sh limited to the default
# `rust` profile, on the release's own build config, plus the Rust PPE and
# Rust FE staged after WED (decision 0111, tools/release/stack.mk). The kernel
# differs from v0.4.1 only by WED, PPE and FE, and /lib/modules comes from one
# kernel ABI.
# Usage: wed-tree.sh SRC WORK CONFIG
#   SRC = this repository, CONFIG = the release's config.buildinfo
#   (downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/)
#   DL = optional existing download directory to reuse
# WORK/wed-bundle.tar.zst holds what assemble.sh and programs.sh need, at
# their tree paths: the sysupgrade image, fwtool, (un)squashfs4,
# sysupgrade-tar.sh and the target toolchain.
set -euo pipefail
src=$(realpath "${1:?checkout of the WED branch}")
work=$(realpath -m "${2:?new work directory}")
cfg=$(realpath "${3:?config.buildinfo}")
dl=${DL:+$(realpath "$DL")}
here=$src/packaging/kernel/wed/tests/integration
export LC_ALL=C RUSTUP_TOOLCHAIN=1.100.1
[[ $(uname -m) == aarch64 ]]
verify() {
    cargo -V | grep -F huacnlee/cargo
    rustc -V | grep -F 'rustc 1.100.1 '
}
verify
mkdir -m 700 "$work"
release=${OWRT_KERNEL_BASE:-25.12.6}
case "$release" in
    25.12.6) config_sha=bb656ba8f55bcf3337e51bb5bf67d737e193405bf6dbe45ec8142babac2f2ec3 ;;
    25.12.7) config_sha=3ab7e73785f2f4e03ab58a94e411a3fd7a4e1f0cb23e543903bdb046d5cd8c69 ;;
    *) echo "Unsupported release $release" >&2; exit 1 ;;
esac
export OWRT_KERNEL_BASE=$release
if [[ $release == 25.12.7 && -n $dl ]]; then
    echo '25.12.7 requires a fresh, private download directory' >&2
    exit 1
fi
WED_INPUTS_ONLY=1 WED_DOWNLOADS=$dl "$here/prepare.sh" "$work/pair"
cd "$work"
if [ -n "$dl" ]; then ln -s "$dl" dl; else mkdir dl; fi
tree=$work/rust
cp -a --reflink=auto pair/owrt "$tree"
ln -s "$work/dl" "$tree/dl"
# The official 25.12.6 filogic build config, so that the kernel .config is the
# release's: ALL_KMODS decides which options are built in. Builder-only
# options (SDK, ImageBuilder, all profiles, all non-shared packages) are left
# out; they do not change the kernel. #84's openwrt.sh wants these packages =y.
echo "$config_sha  $cfg" | sha256sum -c -
grep -vE '^(# )?CONFIG_(TARGET_DEVICE_|TARGET_MULTI_PROFILE|TARGET_ALL_PROFILES|TARGET_PER_DEVICE_ROOTFS|ALL_NONSHARED|SDK|SDK_LLVM_BPF|IB|MAKE_TOOLCHAIN|COLLECT_KERNEL_DEBUG|AUTOREMOVE|JSON_CYCLONEDX_SBOM|PACKAGE_)' "$cfg" > "$tree/.config"
cat "$here/filogic.config" >> "$tree/.config"
if [[ $release == 25.12.7 ]]; then
    # The published release tree already records the release builder revision
    # and build epoch. Do not generate revision strings from the parent repo.
    grep -Fxq r33553-be3d18fc70 "$tree/version"
    grep -Fxq 1797698925 "$tree/version.date"
    python3 "$src/tools/release/25.12.7/archive-base-files.py" "$src" "$tree"
    echo "4b47151d04dfea98dcd5419f23804d686f2a4c2ed25983df9d736e50ebc97e77  $tree/feeds.conf.default" | sha256sum -c -
    (cd "$tree"; ./scripts/feeds update -a
     # Index all pinned feeds, but install only sources providing this
     # profile. Pulling every unrelated feed package creates Kconfig cycles.
     ./scripts/feeds install -p packages attendedsysupgrade-common cgi-io owut
     ./scripts/feeds install -p luci luci luci-ssl luci-app-attendedsysupgrade luci-app-firewall luci-app-package-manager)
    while read -r method feed ref; do
        [[ $method == src-git && ${ref#*^} == "$(git -C "$tree/feeds/$feed" rev-parse HEAD)" ]]
    done < "$tree/feeds.conf.default"
    python3 "$src/tools/release/25.12.7/pin-luci-package-epoch.py" "$tree"
    make -C "$tree" defconfig > package-index.log
    python3 "$src/tools/release/25.12.7/select-packages.py" "$src" "$tree" > selected.config
    # defconfig has populated dependencies; apply explicit selections last.
    while IFS= read -r setting; do
        name=${setting#\# }; name=${name%%=*}; name=${name%% *}
        sed -i -e "/^$name=/d" -e "/^# $name is not set$/d" "$tree/.config"
    done < selected.config
    cat selected.config >> "$tree/.config"
else
# Install what v0.4.1 installs (lib/apk/db/installed), so the tree's root holds
# every module the trial root needs.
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
fi
make -C "$tree" defconfig >defconfig.log
if [[ $release == 25.12.7 ]]; then
    python3 "$src/tools/release/25.12.7/verify-selection.py" "$work/selected.config" "$tree/.config"
fi
"$src/packaging/kernel/wed/openwrt.sh" "$tree" "$work/pair" rust
if [[ $release == 25.12.7 ]]; then
    # All selected .7 sources have been validated and embedded into the new
    # target tree by now; release the duplicate private staging directory.
    mv "$work/pair/dl"/linux-6.12.122.tar.xz "$work/dl/"
    rm -rf -- "$work/pair"
fi
# Rust PPE and FE (#127, #134) as the fe-test2 device trial built them: each in
# its own directory with a MANIFEST that Kernel/Prepare checks, and stack.mk,
# included last, staging WED -> PPE -> FE.
board=$tree/target/linux/mediatek
ppe=$src/packaging/kernel/ppe fe=$src/packaging/kernel/fe
mkdir -p "$board/owrt-ppe/src" "$board/owrt-fe/src"
cp -p "$ppe"/src/*.rs "$board/owrt-ppe/src/"
cp -p "$ppe"/*.h "$ppe"/*.c "$ppe"/*.mk "$ppe"/*.lds "$ppe"/*.sha256 "$ppe/stage.sh" "$board/owrt-ppe/"
cp -p "$ppe/openwrt/filogic.mk" "$board/owrt-ppe/build.inc"
(cd "$board/owrt-ppe" && sha256sum *.h *.c *.mk *.lds *.sha256 src/*.rs stage.sh build.inc > MANIFEST)
cp -p "$fe"/src/*.rs "$board/owrt-fe/src/"
cp -p "$fe"/*.h "$fe"/*.c "$fe"/*.mk "$fe"/*.sha256 "$fe"/*.lds "$fe"/*.awk "$fe"/*.patch "$fe/stage.sh" "$board/owrt-fe/"
cp -p "$fe/openwrt/filogic.mk" "$board/owrt-fe/build.inc"
(cd "$board/owrt-fe" && sha256sum *.h *.c *.mk *.sha256 *.lds *.awk *.patch stage.sh src/*.rs build.inc > MANIFEST)
cp -p "$src/tools/release/stack.mk" "$board/owrt-stack.inc"
sed -i '/^$(eval $(call BuildTarget))$/i include $(TOPDIR)/target/linux/mediatek/owrt-ppe/build.inc\ninclude $(TOPDIR)/target/linux/mediatek/owrt-fe/build.inc\ninclude $(TOPDIR)/target/linux/mediatek/owrt-stack.inc' "$board/Makefile"
[ "$(grep -c '^include $(TOPDIR)/target/linux/mediatek/owrt-' "$board/Makefile")" = 3 ]
if [[ $release == 25.12.7 && ${OWRT_PREPARE_ONLY:-0} == 1 ]]; then
    # The qualification workflow executes the same seven goals as separate
    # visible steps on this runner. Nothing can use another runner's tree.
    printf '%s\n' "$tree" > "$work/prepared-tree.path"
    git -C "$src" rev-parse HEAD > "$work/prepared-tree.source"
    exit 0
fi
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
if [[ $release == 25.12.7 ]]; then
    # The complete candidate consumes the fresh package DB, firmware and
    # userspace in THIS root, never the older project sysupgrade image.
    exit 0
fi
(cd "$tree" && tar -cf - bin/targets/mediatek/filogic/*xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin \
    bin/targets/mediatek/filogic/*xiaomi_mi-router-ax3000t.manifest \
    staging_dir/host/bin/fwtool staging_dir/host/bin/unsquashfs4 staging_dir/host/bin/mksquashfs4 \
    scripts/sysupgrade-tar.sh scripts/functions.sh staging_dir/toolchain-*) | zstd -q -T0 -10 > "$work/wed-bundle.tar.zst"
ls -l "$work/wed-bundle.tar.zst"
