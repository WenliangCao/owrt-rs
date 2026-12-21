#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Real init/LuCI staging against the exact published .7 root. This tests the
# connected converters, NOT image/package ownership or final firmware proof.
set -euo pipefail
s=$(realpath "${1:?repository}");w=$(realpath -m "${2:?fresh scratch directory}");mkdir -m700 "$w";cd "$w"
[[ $(uname -m) == aarch64 && ${CI:-} == true ]]
base=sysupgrade-xiaomi_mi-router-ax3000t
curl -fLsS --retry 3 https://downloads.openwrt.org/releases/25.12.7/targets/mediatek/filogic/openwrt-25.12.7-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin -o stock.bin
echo '1d09340f9311d2b689733c04cb917d8e4934a4ff0dc40f24ed99f4a6e9d30f1a  stock.bin' | sha256sum --strict -c -
tar -xOf stock.bin "$base/root" >stock.sq; sudo unsquashfs -no-progress -d stock stock.sq >/dev/null
mkdir rom; for d in bin etc lib sbin usr www; do sudo cp -a "stock/$d" rom/; done
sudo install -m755 "$s/packaging/image/06-owrt-log-settings" rom/etc/uci-defaults/06-owrt-log-settings
echo '610f043921f86083ef8e28f34acc2f853145469c6ae4f2994670916bb4062a7f  rom/etc/init.d/dnsmasq' | sha256sum --strict -c -
echo '2d412bf29ea25d9dd51dcdc77884e3fe21b91e4ce3e0125ec8749d1799aca39d  rom/usr/share/acl.d/dnsmasq_acl.json' | sha256sum --strict -c -
sudo install -m755 "$s/packaging/openwrt/owrt-dnsmasq/files/dnsmasq.init" rom/etc/init.d/dnsmasq
export CARGO_TARGET_DIR="$w/target" CC_aarch64_unknown_linux_musl=gcc
export RUSTFLAGS='-Ctarget-feature=+crt-static -Clink-arg=-Wl,-z,max-page-size=4096 -Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro'
cd "$s"
for pair in 'init owrt-init' 'luci luci-rs'; do
    read -r comp bin <<<"$pair"; args=(); if [[ $comp == luci ]]; then args=(--features openwrt-25-12-7); fi
    sh tools/cargo.sh build --locked --release --target aarch64-unknown-linux-musl --bin "$bin" "${args[@]}" --manifest-path "components/$comp/Cargo.toml" --message-format json-render-diagnostics >"$w/$comp.json"
    elf=$(python3 -c 'import json,sys; print(next(m["executable"] for l in sys.stdin if (m:=json.loads(l)).get("executable") and m["target"]["name"]==sys.argv[1]))' "$bin" <"$w/$comp.json")
    install -m755 "$elf" "$w/$bin"
done
unset RUSTFLAGS CC_aarch64_unknown_linux_musl
sh tools/cargo.sh run -q --locked --manifest-path components/init/Cargo.toml --example stage -- "$w/rom" "$w/owrt-init" "$w/init-overlay"
# Compile the actual browser and use the exact release tool, not an earlier
# JS/wasm asset or a placeholder with an appropriate file signature.
sh tools/cargo.sh build --locked --release --target wasm32-unknown-unknown --manifest-path components/luci/browser/Cargo.toml --message-format=json-render-diagnostics >"$w/wasm.json"
wasm=$(python3 -c 'import json,sys; print(next(f for l in sys.stdin if (m:=json.loads(l)).get("reason")=="compiler-artifact" for f in m["filenames"] if f.endswith(".wasm")))' <"$w/wasm.json")
cargo install -q wasm-bindgen-cli --version 0.2.130 --locked --root "$w/bindgen"
"$w/bindgen/bin/wasm-bindgen" --version | grep -Fx 'wasm-bindgen 0.2.130'
"$w/bindgen/bin/wasm-bindgen" --target web --no-typescript --out-dir "$w/bindings" --out-name luci "$wasm"
sh tools/cargo.sh run -q --locked --manifest-path components/luci/Cargo.toml --features openwrt-25-12-7 --example stage -- "$w/rom" "$w/luci-rs" "$w/bindings" "$w/luci-overlay"
cd "$w"; cmp owrt-init init-overlay/usr/libexec/owrt-init
cmp owrt-init init-overlay/sbin/service
cmp bindings/luci_bg.wasm luci-overlay/www/luci-static/rs/luci_bg.wasm
cmp bindings/luci.js luci-overlay/www/luci-static/rs/luci.js
sha256sum owrt-init luci-rs bindings/luci.js bindings/luci_bg.wasm >stage-receipt.txt
for d in init-overlay luci-overlay; do printf '%s regular paths: ' "$d"; find "$d" -type f | wc -l; done | tee -a stage-receipt.txt
cat stage-receipt.txt >>"$GITHUB_STEP_SUMMARY"
# Data flow into the separate mixed ownership fixture. A tar preserves the
# actual init/LuCI hard and symbolic aliases during the artifact transfer.
cp "$wasm" owrt_luci_browser.wasm
sha256sum owrt-init luci-rs owrt_luci_browser.wasm >staged-inputs.sha256
tar -cf exact-stage.tar init-overlay luci-overlay owrt-init luci-rs owrt_luci_browser.wasm staged-inputs.sha256
