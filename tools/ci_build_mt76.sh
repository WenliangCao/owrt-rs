#!/bin/sh
# Build the release's patched mt76 kernel modules (spec kernel_module_overrides)
# in a fresh copy of the pinned OpenWrt SDK, from the exact OpenWrt release
# sources plus the spec's reviewed patches. Build host only; no device contact.
set -eu
ver=${OPENWRT_VERSION:?set OPENWRT_VERSION}
repo=$(cd "$(dirname "$0")/.." && pwd)
work=$(cd "${1:?usage: ci_build_mt76.sh WORKDIR}" && pwd)
spec=${OWRT_NATIVE_SPEC:-$repo/packaging/image/native-$ver.json}
# The build changes directory into the SDK; keep the spec reachable.
case "$spec" in /*) ;; *) spec=$repo/$spec ;; esac
test -f "$spec"
command -v jq >/dev/null || { echo "jq is required" >&2; exit 1; }
if [ "$(jq 'has("kernel_module_overrides")' "$spec")" != true ]; then
    echo "spec has no kernel_module_overrides; nothing to build"
    exit 0
fi
openwrt_commit=$(jq -er '.kernel_module_build.openwrt_commit' "$spec")
mt76_date=$(jq -er '.kernel_module_build.mt76_source_date' "$spec")
mt76_commit=$(jq -er '.kernel_module_build.mt76_source_version' "$spec")

set -- "$work"/dl/openwrt-sdk-"$ver"-*.tar.*
[ "$#" = 1 ] && [ -f "$1" ] || { echo "verified SDK archive not found in $work/dl" >&2; exit 1; }
test -f "$work/out/sdk-downloads-verified"
sdk=$work/mt76-sdk
rm -rf "$sdk" "$work/kmod"
mkdir -p "$sdk" "$work/kmod"
tar -xf "$1" -C "$sdk" --strip-components=1

src=$work/mt76-openwrt
if [ ! -d "$src/.git" ]; then
    git clone -q --filter=blob:none --no-checkout https://github.com/openwrt/openwrt.git "$src"
    git -C "$src" sparse-checkout init --cone
    git -C "$src" sparse-checkout set package/kernel/mac80211 package/kernel/mt76 \
        package/firmware/wireless-regdb package/libs/libnl-tiny
fi
git -C "$src" fetch -q --depth 1 origin "$openwrt_commit"
git -C "$src" checkout -q "$openwrt_commit"
for d in kernel/mac80211 kernel/mt76 firmware/wireless-regdb libs/libnl-tiny; do
    rm -rf "$sdk/package/$d"
    mkdir -p "$sdk/package/$(dirname "$d")"
    cp -a "$src/package/$d" "$sdk/package/$d"
done
# The pinned release must still build the mt76 version the spec reviewed.
grep -qx "PKG_SOURCE_DATE:=$mt76_date" "$sdk/package/kernel/mt76/Makefile" ||
    { echo "mt76 package source date differs from $mt76_date" >&2; exit 1; }
grep -qx "PKG_SOURCE_VERSION:=$mt76_commit" "$sdk/package/kernel/mt76/Makefile" ||
    { echo "mt76 package source version differs from $mt76_commit" >&2; exit 1; }
mkdir -p "$sdk/package/kernel/mt76/patches"
# Loops read from files, not pipes, so a failure inside them stops the script.
jq -r '.kernel_module_overrides[].patch' "$spec" | sort -u > "$work/out/mt76-patches.txt"
while read -r patch; do
    cp "$repo/$patch" "$sdk/package/kernel/mt76/patches/$(basename "$patch")"
done < "$work/out/mt76-patches.txt"

cd "$sdk"
printf '%s\n' \
    '# CONFIG_ALL is not set' \
    '# CONFIG_ALL_KMODS is not set' \
    '# CONFIG_ALL_NONSHARED is not set' \
    'CONFIG_PACKAGE_libnl-tiny=m' \
    'CONFIG_PACKAGE_kmod-mac80211=m' \
    'CONFIG_PACKAGE_kmod-mt7915e=m' > .config
make defconfig > "$work/out/mt76-defconfig.log" 2>&1
jobs=$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 1)
for p in libs/libnl-tiny kernel/mac80211 kernel/mt76; do
    make "package/$p/compile" -j"$jobs" > "$work/out/mt76-$(basename "$p").log" 2>&1 ||
        { tail -80 "$work/out/mt76-$(basename "$p").log"; exit 1; }
done
# Take the modules from the built packages: OpenWrt strips them when packaging,
# exactly as the stock modules in the image were.
packaged=$work/mt76-packaged
rm -rf "$packaged"; mkdir "$packaged"
find bin -name 'kmod-mt7*.apk' -exec "$sdk/staging_dir/host/bin/apk" extract --allow-untrusted \
    --no-chown --destination "$packaged" {} + > "$work/out/mt76-extract.log" 2>&1
jq -r '.kernel_module_overrides | keys[]' "$spec" > "$work/out/mt76-modules.txt"
while read -r path; do
    test -f "$packaged/$path" || { echo "built packages lack $path" >&2; exit 1; }
    cp "$packaged/$path" "$work/kmod/$(basename "$path")"
done < "$work/out/mt76-modules.txt"
(cd "$work/kmod" && sha256sum ./*.ko)
