#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Two ordinary, independently signed installs of a public data file. This is
# a positive contract/reproducibility check of apk, not a complete firmware.
set -euo pipefail
s=$(realpath "${1:?repository}");w=$(realpath -m "${2:?fresh scratch dir}");mkdir -m700 "$w";cd "$w"
[[ $(uname -m) == x86_64 && ${CI:-} == true ]]
origin=https://downloads.openwrt.org/releases/25.12.7/targets/mediatek/filogic
sdk=openwrt-sdk-25.12.7-mediatek-filogic_gcc-14.3.0_musl.Linux-x86_64
image=openwrt-25.12.7-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin
for f in "$sdk.tar.zst" "$image"; do curl -fsSL --retry 3 "$origin/$f" -o "$f";done
printf '%s  %s\n' de190954b4beff475f1b1a4dcd076ad55612a66ab3db4e01abada876ef8348bb "$sdk.tar.zst" 1d09340f9311d2b689733c04cb917d8e4934a4ff0dc40f24ed99f4a6e9d30f1a "$image" | sha256sum --strict -c -
tar --zstd -xf "$sdk.tar.zst" "$sdk/staging_dir/host";host="$w/$sdk/staging_dir/host/bin";apk="$host/apk";test -x "$apk"
"$apk" --version
base=sysupgrade-xiaomi_mi-router-ax3000t;tar -xOf "$image" "$base/root" >stock.sq
export SOURCE_DATE_EPOCH=1797698925 TZ=UTC LC_ALL=C
for label in direct-a direct-b direct-c direct-d index-a index-b; do
    d="$w/$label";mkdir -m700 "$d";cd "$d"
    sudo "$host/unsquashfs4" -no-progress -d final-root "$w/stock.sq" >/dev/null
    sudo find final-root/etc/apk/keys -type f -exec sha256sum '{}' + | sort >keyring.before
    mkdir -p payload/usr/share/acl.d stage-keys;chmod 755 stage-keys
    cp "$s/packaging/openwrt/owrt-dnsmasq/files/dnsmasq_acl.json" payload/usr/share/acl.d/dnsmasq_acl.json
    sudo chown -R 0:0 payload;sudo find payload -exec touch -hd "@$SOURCE_DATE_EPOCH" '{}' +
    # The release's standard build-local signer, outside the input root.
    (umask 077;openssl ecparam -name prime256v1 -genkey -noout -out build-local.pem)
    openssl ec -in build-local.pem -pubout -out stage-keys/public-key.pem
    name=owrt-qa-public-file
    mkdir -m755 repo
    if [[ $label == index-* ]]; then
        artifact="$d/repo/$name-25.12.7-r1.apk"; opts=()
    else
        artifact="$d/native.apk"; opts=(--sign "$d/build-local.pem")
    fi
    sudo env SOURCE_DATE_EPOCH="$SOURCE_DATE_EPOCH" "$apk" mkpkg --files payload --output "$artifact" "${opts[@]}" \
        --info name:"$name" --info version:25.12.7-r1 --info arch:aarch64_cortex-a53 --info 'description:one public release ACL' \
        --info 'license:GPL-2.0-or-later' --info origin:owrt-rs --info replaces-priority:100 --info 'depends:dnsmasq=2.93-r6' --info 'replaces:dnsmasq'
    if [[ $label == index-* ]]; then
        # OpenWrt's package-pack.mk + package/Makefile: assemble deterministic
        # package, sign the repository index and install by its exact version.
        # Never disable verification in an install, or trust a random mirror.
        (cd repo; sudo env SOURCE_DATE_EPOCH="$SOURCE_DATE_EPOCH" "$apk" mkndx --sign "$d/build-local.pem" --output packages.adb "$name-25.12.7-r1.apk")
        install=(--repository "file://$d/repo/packages.adb" "$name=25.12.7-r1")
    else
        install=("$artifact")
    fi
    sudo unshare --net -- "$apk" add --no-network --no-scripts --no-cache --root "$d/final-root" --keys-dir "$d/stage-keys" --repositories-file /dev/null --arch aarch64_cortex-a53 "${install[@]}"
    sudo find final-root/etc/apk/keys -type f -exec sha256sum '{}' + | sort >keyring.after;cmp keyring.before keyring.after
    cmp payload/usr/share/acl.d/dnsmasq_acl.json final-root/usr/share/acl.d/dnsmasq_acl.json
    python3 - "$s" "$d/final-root" <<'PY'
import pathlib,runpy,sys
r,o=runpy.run_path(str(pathlib.Path(sys.argv[1])/'tools/release/25.12.7/verify-root.py'))['read'](pathlib.Path(sys.argv[2]))
assert r['owrt-qa-public-file']['V']=='25.12.7-r1' and r['dnsmasq']['V']=='2.93-r6'
assert o['usr/share/acl.d/dnsmasq_acl.json']=={'owrt-qa-public-file'},o['usr/share/acl.d/dnsmasq_acl.json']
PY
    echo "=== installed public APK record for $label ==="
    awk 'BEGIN{RS="";FS="\n"}/P:owrt-qa-public-file/{for(i=1;i<=NF;i++)if($i~/^[CPVSIt]:/)print $i}' final-root/lib/apk/db/installed
    if [[ $label == direct-* && $label != direct-a ]]; then
        diff -u "$w/direct-a/final-root/lib/apk/db/installed" final-root/lib/apk/db/installed | head -18 || :
    fi
    sudo rm -f final-root/dev/console
    sudo env SOURCE_DATE_EPOCH=$SOURCE_DATE_EPOCH "$host/mksquashfs4" final-root root.sq -nopad -noappend -root-owned \
       -comp xz -Xpreset 9 -Xe -Xlc 0 -Xlp 2 -Xpb 2 -b 256k -no-xattrs -p '/dev/console c 600 0 0 5 1' -quiet -no-progress
done
cd "$w"
# Print only public package metadata, never the temporary signer contents.
for l in direct-{a,b,c,d} index-{a,b}; do
    echo "=== $l ==="; awk 'BEGIN{RS="";FS="\n"}/P:owrt-qa-public-file/{for(i=1;i<=NF;i++)if($i~/^[CPVSIt]:/)print $i}' "$l/final-root/lib/apk/db/installed"
done
for l in b c d; do diff -u direct-a/final-root/lib/apk/db/installed "direct-$l/final-root/lib/apk/db/installed" | head -18 || :; done
cmp index-a/final-root/lib/apk/db/installed index-b/final-root/lib/apk/db/installed
cmp index-a/root.sq index-b/root.sq
sha256sum index-a/root.sq index-b/root.sq >receipt.txt;printf 'Two independent offline installs; original update keys unchanged; one unique replaced file; whole recompressed control roots equal. NOT full firmware.\n' >> receipt.txt
cat receipt.txt | tee -a "$GITHUB_STEP_SUMMARY"
