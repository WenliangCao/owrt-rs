#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# All native ownership paths, on a fresh genuine .7 ROM. Nineteen ELF payload
# sizes/aliases come from the public v0.6.0 image; init/LuCI/Wasm, event hooks,
# manifests, layout generator and transaction are current. Not a new product,
# boot test or speed comparison. Do not retain or upload the fixture image.
set -euo pipefail
s=$(realpath "${1:?checkout}"); stage=$(realpath "${2:?verified current init/LuCI stage tar}")
w=$(realpath -m "${3:?new scratch}"); mkdir -m700 "$w";cd "$w"
[[ $(uname -m) == x86_64 && ${CI:-} == true ]]
export SOURCE_DATE_EPOCH=1797698925 LC_ALL=C TZ=UTC
origin=https://downloads.openwrt.org/releases/25.12.7/targets/mediatek/filogic
sdk=openwrt-sdk-25.12.7-mediatek-filogic_gcc-14.3.0_musl.Linux-x86_64
image=openwrt-25.12.7-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin
for f in "$sdk.tar.zst" "$image"; do curl -fsSL --retry 3 "$origin/$f" -o "$f";done
curl -fsSL --retry 3 'https://github.com/WenliangCao/owrt-rs/releases/download/v0.6.0/owrt-0.6.0-openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin' -o previous.bin
printf '%s  %s\n' de190954b4beff475f1b1a4dcd076ad55612a66ab3db4e01abada876ef8348bb "$sdk.tar.zst" 1d09340f9311d2b689733c04cb917d8e4934a4ff0dc40f24ed99f4a6e9d30f1a "$image" 3cfca10ee024f20bf0df16afa7722fe8f3f0ff33a25bdf97e79985e64d47b99c previous.bin | sha256sum --strict -c -
tar --zstd -xf "$sdk.tar.zst" "$sdk/staging_dir/host";host="$w/$sdk/staging_dir/host/bin"
for n in stock previous;do f=$image;[[ $n != previous ]] || f=previous.bin
    tar -xOf "$f" sysupgrade-xiaomi_mi-router-ax3000t/root > "$n.sq"
    sudo "$host/unsquashfs4" -no-progress -d "$n" "$n.sq" >/dev/null
done
mkdir -p fixture/programs/elf;cd fixture
tar -xf "$stage"
sha256sum --strict -c staged-inputs.sha256
python3 "$s/tools/release/25.12.7/verify-root.py" official "$w/stock"
printf '%s\n' "NON-PRODUCT ownership fixture: v0.6.0 ELF plus new init/LuCI/Wasm $(git -C "$s" rev-parse HEAD)" >programs/build.txt
while read -r name path;do
    [[ -f $w/previous/$path && ! -L $w/previous/$path ]]
    cp "$w/previous/$path" "programs/elf/$name"
    echo "$(sha256sum "programs/elf/$name" | cut -c1-64)  $name  v0.6.0-public-ELF  path:$path" >>programs/build.txt
done <<'INPUT'
fw4-rs sbin/fw4
httpd-rs usr/sbin/uhttpd
logd-rs sbin/logd
netifd-rs sbin/netifd
procd-rs sbin/procd
reload-config-rs sbin/reload_config
uci-rs sbin/uci
ubusd-rs sbin/ubusd
odhcpd-rs usr/sbin/odhcpd
rpcd-rs sbin/rpcd
system-rs usr/libexec/system-rs
fwtool usr/bin/fwtool
uclient-fetch bin/uclient-fetch
ujail-rs sbin/ujail
udhcpc-rs sbin/udhcpc
odhcp6c-rs usr/sbin/odhcp6c
fstools-rs sbin/mount_root
entropy-rs sbin/urngd
dnsmasq-rs usr/sbin/dnsmasq
INPUT
for name in owrt-init luci-rs owrt_luci_browser.wasm;do
    cp "$name" "programs/elf/$name"
    echo "$(sha256sum "programs/elf/$name" | cut -c1-64)  $name  current-build  isolated-stage" >>programs/build.txt
done
python3 "$s/tools/release/25.12.7/native-payload.py" "$s" "$w/stock" programs "$PWD"
sudo chown -R 0:0 payload
sudo find payload -exec touch -hd "@$SOURCE_DATE_EPOCH" '{}' +
readarray -t info < <(python3 - <<'PY'
import json
owners=json.load(open('owners.json'))
print('depends:'+' '.join(f'{n}={v}' for n,v in owners.items())+' !owrt-fw4 !owrt-httpd !owrt-logd !owrt-reload-config !owrt-rpcd !owrt-switch !owrt-ubusd !owrt-uci')
print('replaces:'+' '.join(owners))
PY
)
test "${#info[@]}" = 2
bash "$s/tools/release/25.12.7/install-native-apk.sh" "$host/apk" "$w/stock" "$PWD/payload" "$PWD/native.apk" \
    --info name:owrt-control-plane --info version:25.12.7-r1 --info arch:aarch64_cortex-a53 --info 'description:NOT A PRODUCT public packaging control' --info 'license:GPL-2.0-or-later' --info origin:owrt-rs --info replaces-priority:100 --info "${info[0]}" --info "${info[1]}"
python3 "$s/tools/release/25.12.7/verify-overlay.py" payload "$w/stock" | tee ownership.txt
test -z "$(sudo find "$w/stock" -name '*.apk-new' -print -quit)"
echo '27d61d827d64ccf2f46dce5f52aec6279404d4a00686dafb22f52f3b4ee675f8  ../stock/etc/apk/keys/openwrt-25.12.pem' | sha256sum -c -
# Reopen the ordinary image format; alias and real package owner must survive.
sudo rm -f "$w/stock/dev/console"
sudo env SOURCE_DATE_EPOCH="$SOURCE_DATE_EPOCH" "$host/mksquashfs4" "$w/stock" mixed.sq -nopad -noappend -root-owned \
   -comp xz -Xpreset 9 -Xe -Xlc 0 -Xlp 2 -Xpb 2 -b 256k -no-xattrs -p '/dev/console c 600 0 0 5 1' -quiet -no-progress
sudo "$host/unsquashfs4" -no-progress -d readback mixed.sq >/dev/null
python3 "$s/tools/release/25.12.7/verify-overlay.py" payload readback | tee -a ownership.txt
bash "$s/tools/release/25.12.7/read-elf-root.sh" readback elf-dependencies.json
printf '19 released ARM ELF, current init/LuCI/browser assets, complete current overlay transaction; not a current full candidate.\n' >>ownership.txt
cat ownership.txt >>"$GITHUB_STEP_SUMMARY"
