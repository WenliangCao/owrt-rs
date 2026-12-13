#!/bin/sh
# Build the pinned OpenWrt 25.12.6 mediatek/filogic kmod-mt7915e with every patch in packaging/kernel/mt76/patches.
set -eu
WORK=$(cd "$(mkdir -p "${1:-$(pwd)/work}" && echo "${1:-$(pwd)/work}")" && pwd)
OPENWRT_VERSION=25.12.6
OPENWRT_COMMIT=64900e756efa667774214f9c6b17c113222e01f7
MT76_COMMIT=39c960c3ada558b4c2e7915772483d3731573d09
SDK_URL="https://downloads.openwrt.org/releases/$OPENWRT_VERSION/targets/mediatek/filogic/openwrt-sdk-25.12.6-mediatek-filogic_gcc-14.3.0_musl.Linux-x86_64.tar.zst"
SDK_SHA256=1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e
PATCH_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)/packaging/kernel/mt76/patches
[ "$(uname -m)" = x86_64 ] || { echo "error: OpenWrt SDK build requires x86_64 host" >&2; exit 2; }
mkdir -p "$WORK/dl" "$WORK/out"
SDK_TAR=$WORK/dl/openwrt-sdk.tar.zst
if [ ! -f "$SDK_TAR" ]; then curl -LfsS "$SDK_URL" -o "$SDK_TAR"; fi
echo "$SDK_SHA256  $SDK_TAR" | sha256sum -c -
SDK_DIR=$WORK/sdk
[ -d "$SDK_DIR" ] || { mkdir "$SDK_DIR"; tar -I zstd -xf "$SDK_TAR" -C "$SDK_DIR" --strip-components=1; }
OWRT=$WORK/openwrt
if [ ! -d "$OWRT/.git" ]; then
  git clone -q --filter=blob:none --no-checkout https://github.com/openwrt/openwrt.git "$OWRT"
  git -C "$OWRT" sparse-checkout init --cone
  git -C "$OWRT" sparse-checkout set package/kernel/mac80211 package/kernel/mt76 package/firmware/wireless-regdb package/libs/libnl-tiny
fi
git -C "$OWRT" fetch -q --depth 1 origin "$OPENWRT_COMMIT"
git -C "$OWRT" checkout -q "$OPENWRT_COMMIT"
for d in kernel/mac80211 kernel/mt76 firmware/wireless-regdb libs/libnl-tiny; do
  rm -rf "$SDK_DIR/package/$d"; mkdir -p "$SDK_DIR/package/$(dirname "$d")"; cp -a "$OWRT/package/$d" "$SDK_DIR/package/$d"
done
cp "$PATCH_DIR"/*.patch "$SDK_DIR/package/kernel/mt76/patches/"
cd "$SDK_DIR"
printf '%s\n' \
  '# CONFIG_ALL is not set' \
  '# CONFIG_ALL_KMODS is not set' \
  '# CONFIG_ALL_NONSHARED is not set' \
  'CONFIG_PACKAGE_libnl-tiny=m' \
  'CONFIG_PACKAGE_kmod-mac80211=m' \
  'CONFIG_PACKAGE_kmod-mt7915e=m' > .config
make defconfig >/dev/null
J=$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 1)
make package/libs/libnl-tiny/compile -j"$J" V=s
make package/kernel/mac80211/compile -j"$J" V=s
make package/kernel/mt76/compile -j"$J" V=s
APK=$(find bin/packages bin/targets -name 'kmod-mt7915e*.apk' 2>/dev/null | head -1)
KO=$(find build_dir -name mt7915e.ko | head -1)
[ -n "$APK" ] && [ -n "$KO" ] || { echo "error: built APK or mt7915e.ko not found" >&2; exit 1; }
BUILT_VERMAGIC=$(modinfo -F vermagic "$KO" 2>/dev/null || strings "$KO" | sed -n 's/^vermagic=//p' | head -1)
BUILT_DEPENDS=$(modinfo -F depends "$KO" 2>/dev/null || strings "$KO" | sed -n 's/^depends=//p' | head -1)
# Resolve the stock kmod directory from the target package index and compare vermagic plus depends.
STOCK_BASE="https://downloads.openwrt.org/releases/$OPENWRT_VERSION/targets/mediatek/filogic/kmods"
KVER=${BUILT_VERMAGIC%% *}
STOCK_DIR=$(curl -LfsS "$STOCK_BASE/" | sed -n 's/.*href="\([^"]*\)\/".*/\1/p' | grep "^$KVER-" | head -1 || true)
STOCK_VERMAGIC=unavailable
STOCK_DEPENDS=unavailable
STOCK_APK=
APK_BIN=$SDK_DIR/staging_dir/host/bin/apk
if [ ! -x "$APK_BIN" ]; then
  APK_STATIC_URL=https://dl-cdn.alpinelinux.org/alpine/v3.23/main/x86_64/apk-tools-static-3.0.11-r0.apk
  APK_STATIC_SHA256=2f09bd13af3e6c215ec26c4520b38c33013a5700a0e99a6d6625f9a1a3722a8e
  APK_STATIC_PKG=$WORK/dl/apk-tools-static.apk
  APK_BIN=$WORK/apk-tools/sbin/apk.static
  if [ ! -x "$APK_BIN" ]; then
    [ -f "$APK_STATIC_PKG" ] || curl -LfsS "$APK_STATIC_URL" -o "$APK_STATIC_PKG"
    echo "$APK_STATIC_SHA256  $APK_STATIC_PKG" | sha256sum -c -
    mkdir -p "$WORK/apk-tools"
    tar -xzf "$APK_STATIC_PKG" -C "$WORK/apk-tools" sbin/apk.static
  fi
fi

if [ -n "$STOCK_DIR" ]; then
  STOCK_NAME=$(curl -LfsS "$STOCK_BASE/$STOCK_DIR/" | sed -n 's/.*href="\(kmod-mt7915e[^"]*\.apk\)".*/\1/p' | head -1 || true)
  if [ -n "$STOCK_NAME" ]; then
    STOCK_APK=$WORK/dl/$STOCK_NAME
    curl -LfsS "$STOCK_BASE/$STOCK_DIR/$STOCK_NAME" -o "$STOCK_APK"
    rm -rf "$WORK/stock-apk"; mkdir -p "$WORK/stock-apk"
    "$APK_BIN" extract --allow-untrusted --destination "$WORK/stock-apk" "$STOCK_APK"
    STOCK_KO=$(find "$WORK/stock-apk" -name mt7915e.ko 2>/dev/null | head -1 || true)
    [ -n "$STOCK_KO" ] && STOCK_VERMAGIC=$(modinfo -F vermagic "$STOCK_KO" 2>/dev/null || strings "$STOCK_KO" | sed -n 's/^vermagic=//p' | head -1)
    [ -n "$STOCK_KO" ] && STOCK_DEPENDS=$(modinfo -F depends "$STOCK_KO" 2>/dev/null || strings "$STOCK_KO" | sed -n 's/^depends=//p' | head -1)
  fi
fi
MATCH=false; [ -n "$BUILT_VERMAGIC" ] && [ "$BUILT_VERMAGIC" = "$STOCK_VERMAGIC" ] && MATCH=true
DEPENDS_MATCH=false; [ -n "$BUILT_DEPENDS" ] && [ "$BUILT_DEPENDS" = "$STOCK_DEPENDS" ] && DEPENDS_MATCH=true
PATCHES=$(cd "$PATCH_DIR" && sha256sum *.patch | awk '{printf "%s\"%s\": \"%s\"", s, $2, $1; s = ", "}')
KO_SHA=$(sha256sum "$KO" | awk '{print $1}')
APK_SHA=$(sha256sum "$APK" | awk '{print $1}')
APK_BASE=$(basename "$APK")
cp "$KO" "$WORK/out/mt7915e.ko"; cp "$APK" "$WORK/out/$APK_BASE"
{
  printf '{\n'
  printf '  "openwrt_version": "%s",\n' "$OPENWRT_VERSION"
  printf '  "openwrt_commit": "%s",\n' "$OPENWRT_COMMIT"
  printf '  "mt76_commit": "%s",\n' "$MT76_COMMIT"
  printf '  "patches_sha256": {%s},\n' "$PATCHES"
  printf '  "built_ko_sha256": "%s",\n' "$KO_SHA"
  printf '  "built_apk_sha256": "%s",\n' "$APK_SHA"
  printf '  "built_vermagic": "%s",\n' "$BUILT_VERMAGIC"
  printf '  "stock_vermagic": "%s",\n' "$STOCK_VERMAGIC"
  printf '  "vermagic_match": %s,\n' "$MATCH"
  printf '  "built_depends": "%s",\n' "$BUILT_DEPENDS"
  printf '  "stock_depends": "%s",\n' "$STOCK_DEPENDS"
  printf '  "depends_match": %s,\n' "$DEPENDS_MATCH"
  printf '  "rollback_trial": "%s",\n' 'RAM-only /tmp trial via tools/mt7915_kmod_trial_guard.sh; reboot restores untouched ROM/overlay'
  printf '  "rollback_persisted_package": "%s"\n' 'apk add --force-reinstall kmod-mt7915e'
  printf '}\n'
} > "$WORK/out/mt7915e-manifest.json"
if command -v jq >/dev/null 2>&1; then jq empty "$WORK/out/mt7915e-manifest.json"; fi
(cd "$WORK/out" && sha256sum mt7915e.ko "$APK_BASE" mt7915e-manifest.json > SHA256SUMS)
echo "built: $KO"; echo "patches: {$PATCHES}"; echo "parameters:"; strings "$KO" | sed -n 's/^parmtype=/  /p'; echo "vermagic built=$BUILT_VERMAGIC stock=$STOCK_VERMAGIC match=$MATCH"; echo "depends built=$BUILT_DEPENDS stock=$STOCK_DEPENDS match=$DEPENDS_MATCH"; echo "out: $WORK/out"
[ "$MATCH" = true ] && [ "$DEPENDS_MATCH" = true ] || { echo "error: built/stock vermagic or depends mismatch/unavailable" >&2; exit 1; }
