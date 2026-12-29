#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Fresh, source-built .7 sysupgrade input; local APK transaction; no device.
set -euo pipefail
export LC_ALL=C TZ=UTC SOURCE_DATE_EPOCH=1797698925 RUSTUP_TOOLCHAIN=1.100.1
S=$(realpath "${1:?repository}"); E=$(realpath "${2:?programs output}"); T=$(realpath "${3:?source-build root}")
O=$(realpath -m "${4:?new assembly directory}"); B=sysupgrade-xiaomi_mi-router-ax3000t
HERE=$S/tools/release/25.12.7
test "$(uname -m)" = aarch64
test "$(git -C "$S" rev-parse HEAD)" = "$(head -n1 "$E/build.txt")"
test -z "$(git -C "$S" status --porcelain)"
cargo -V | grep -F huacnlee/cargo
mkdir -m 700 "$O"; cd "$O"
mkdir base
images=("$T"/bin/targets/mediatek/filogic/*xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin)
test "${#images[@]}" = 1
tar -xf "${images[0]}" -C base "$B/CONTROL" "$B/kernel" "$B/root"
host=$T/staging_dir/host/bin
"$host/fwtool" -i base.meta "${images[0]}"
# No device nodes are needed for composition; /dev/console is produced by
# mksquashfs' pseudo-file rule at the original major/minor.
# The untouched official DTB is checked BEFORE applying the pre-existing
# project AN8855 profile in packaging/kernel/wed/board.patch. Here the
# finished FIT must equal the already released project's *post-patch* DTB.
dumpimage -T flat_dt -p 1 -o extracted-board.dtb "base/$B/kernel"
echo '5ebbe0671eabe9b16f08573a6bc26192d7552e7447aadbc4c8a090c5b2ee1f3f  extracted-board.dtb' | sha256sum --strict -c -
switch=$(fdtget extracted-board.dtb /__symbols__ switch)
test "$switch" = /soc/ethernet@15100000/mdio-bus/switch@1f
test "$(fdtget extracted-board.dtb "$switch" compatible)" = mediatek,mt7531
test "$(fdtget extracted-board.dtb "$switch" status)" = disabled
test "$(fdtget extracted-board.dtb /chosen bootargs-append)" = ' loglevel=4'
test "$(fdtget extracted-board.dtb /soc/ethernet@15100000/mdio-bus/mfd@1 compatible)" = airoha,an8855-mfd
mkdir program-input
sudo "$host/unsquashfs4" -no-progress -d source-root base/"$B"/root >/dev/null
python3 "$HERE/verify-root.py" source source-root
# The project hotplug defaults and dnsmasq jail/restart changes are inputs to
# the init-stage converter, not stock firmware. Do not edit the source root.
# Copy only paths this staging program can read, avoiding real/pseudo devices.
for dir in bin etc lib sbin usr www; do sudo cp -a "source-root/$dir" program-input/; done
sudo install -m755 "$S/packaging/image/06-owrt-log-settings" program-input/etc/uci-defaults/06-owrt-log-settings
echo "610f043921f86083ef8e28f34acc2f853145469c6ae4f2994670916bb4062a7f  program-input/etc/init.d/dnsmasq" | sha256sum --check
echo "2d412bf29ea25d9dd51dcdc77884e3fe21b91e4ce3e0125ec8749d1799aca39d  program-input/usr/share/acl.d/dnsmasq_acl.json" | sha256sum --check
sudo install -m755 "$S/packaging/openwrt/owrt-dnsmasq/files/dnsmasq.init" program-input/etc/init.d/dnsmasq
(cd "$S"; sh tools/cargo.sh run -q --locked --manifest-path components/init/Cargo.toml --example stage \
  -- "$O/program-input" "$E/elf/owrt-init" "$O/init-overlay")
"${WASM_BINDGEN:-wasm-bindgen}" --version | grep -F 'wasm-bindgen 0.2.130'
"${WASM_BINDGEN:-wasm-bindgen}" --target web --no-typescript --out-dir bindings --out-name luci "$E/elf/owrt_luci_browser.wasm"
(cd "$S"; sh tools/cargo.sh run -q --locked --manifest-path components/luci/Cargo.toml --features openwrt-25-12-7 --example stage \
  -- "$O/program-input" "$E/elf/luci-rs" "$O/bindings" "$O/luci-overlay")
python3 "$HERE/native-payload.py" "$S" source-root "$E" "$O"
sudo chown -R 0:0 payload
# Allow packages to use the exact installed versions they are replacing;
# do not transplant module files or hand-edit the APK database.
readarray -t info < <(python3 - <<'PY'
import json
owners=json.load(open('owners.json'))
# Retain the published product's eight exclusion constraints. Split legacy
# packages cannot be installed on top of the combined .7 native owner.
conflicts='!owrt-fw4 !owrt-httpd !owrt-logd !owrt-reload-config !owrt-rpcd !owrt-switch !owrt-ubusd !owrt-uci'
print('depends:'+' '.join(f'{name}={ver}' for name,ver in owners.items())+' '+conflicts)
print('replaces:'+' '.join(owners))
PY
)
test "${#info[@]}" = 2
arch=aarch64_cortex-a53; apk=$host/apk
sudo find payload -exec touch -hd "@$SOURCE_DATE_EPOCH" {} +
sudo cp -a source-root final-root
# Produce and install the native package using the individually verified,
# build-only offline transaction; the update trust store remains official.
bash "$HERE/install-native-apk.sh" "$apk" "$O/final-root" "$O/payload" "$O/native.apk" \
  --info name:owrt-control-plane --info version:25.12.7-r1 \
  --info arch:"$arch" --info 'description:owrt-rs native AX3000T runtime' --info 'license:GPL-2.0-only AND GPL-2.0-or-later AND Apache-2.0' \
  --info "origin:owrt-rs" --info "replaces-priority:100" --info "${info[0]}" --info "${info[1]}"
python3 "$HERE/verify-root.py" native final-root
python3 "$HERE/verify-overlay.py" payload final-root
sudo rm -f final-root/dev/console
sudo env SOURCE_DATE_EPOCH=$SOURCE_DATE_EPOCH "$host/mksquashfs4" final-root root.sq \
  -nopad -noappend -root-owned -comp xz -Xpreset 9 -Xe -Xlc 0 -Xlp 2 -Xpb 2 -b 256k -no-xattrs \
  -p '/dev/console c 600 0 0 5 1' -quiet -no-progress
sysupgrade=owrt-rs-candidate-25.12.7-ax3000t-sysupgrade.bin
TOPDIR=$T sh "$T/scripts/sysupgrade-tar.sh" --board xiaomi_mi-router-ax3000t --kernel "base/$B/kernel" --rootfs root.sq "$sysupgrade"
"$host/fwtool" -I base.meta "$sysupgrade"
"$host/fwtool" -i final.meta "$sysupgrade"; cmp base.meta final.meta
mkdir verify; tar -xf "$sysupgrade" -C verify "$B/CONTROL" "$B/kernel" "$B/root"
cmp "base/$B/CONTROL" "verify/$B/CONTROL"; cmp "base/$B/kernel" "verify/$B/kernel"
python3 "$S/tools/release/firmware-acceptance/root-member.py" root.sq "verify/$B/root" | tee root-member.json
sudo "$host/unsquashfs4" -no-progress -d verify-root "verify/$B/root" >/dev/null
python3 "$HERE/verify-root.py" native verify-root; python3 "$HERE/verify-overlay.py" payload verify-root
bash "$HERE/read-elf-root.sh" verify-root elf-dependencies.json
sha256sum "$sysupgrade" root.sq native.apk > SHA256SUMS; cat SHA256SUMS
