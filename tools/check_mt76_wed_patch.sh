#!/bin/sh
# Offline/reproducible verifier for the mt7915 WED RED watermark patch.

set -eu

PATCH_FILE=${PATCH_FILE:-$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)/packaging/kernel/mt76/patches/900-wifi-mt76-mt7915-tunable-wed-red-watermark.patch}
MT76_DIR=
OPENWRT_PATCHES=

usage() {
    echo "usage: $0 [--mt76-dir DIR] [--openwrt-patches DIR] [PATCH]" >&2
    exit 2
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --mt76-dir)
            [ "$#" -ge 2 ] || usage
            MT76_DIR=$2
            shift 2
            ;;
        --openwrt-patches)
            [ "$#" -ge 2 ] || usage
            OPENWRT_PATCHES=$2
            shift 2
            ;;
        --help|-h)
            usage
            ;;
        *)
            PATCH_FILE=$1
            shift
            ;;
    esac
done

[ -f "$PATCH_FILE" ] || {
    echo "error: patch not found: $PATCH_FILE" >&2
    exit 1
}

for target in mt7915/debugfs.c mt7915/mcu.c mt7915/mmio.c mt7915/mt7915.h; do
    grep -q "^diff --git a/$target b/$target" "$PATCH_FILE" || {
        echo "error: patch lacks target $target" >&2
        exit 1
    }
done
for symbol in \
    MT7915_WED_RED_DEFAULT_HIGH \
    mt7915_mcu_set_red_watermark \
    mt7915_wed_red_get_defaults \
    wed_red_watermark; do
    grep -q "$symbol" "$PATCH_FILE" || {
        echo "error: patch lacks expected symbol $symbol" >&2
        exit 1
    }
done

if [ -z "$MT76_DIR" ] && [ -z "$OPENWRT_PATCHES" ]; then
    echo "offline format check: ok ($PATCH_FILE)"
    exit 0
fi

[ -n "$MT76_DIR" ] && [ -n "$OPENWRT_PATCHES" ] || {
    echo "error: --mt76-dir and --openwrt-patches must be used together" >&2
    exit 2
}
[ -d "$MT76_DIR/mt7915" ] || {
    echo "error: not an mt76 checkout: $MT76_DIR" >&2
    exit 1
}
[ -d "$OPENWRT_PATCHES" ] || {
    echo "error: OpenWrt patch directory not found: $OPENWRT_PATCHES" >&2
    exit 1
}
command -v git >/dev/null 2>&1 || {
    echo "error: git is required for zero-fuzz patch verification" >&2
    exit 1
}

TMPDIR=$(mktemp -d)
trap 'rm -rf "$TMPDIR"' EXIT HUP INT TERM
cp -a "$MT76_DIR/." "$TMPDIR/mt76"
cd "$TMPDIR/mt76"

count=0
for upstream_patch in "$OPENWRT_PATCHES"/*.patch; do
    [ -e "$upstream_patch" ] || break
    git apply --check "$upstream_patch" >/dev/null
    git apply "$upstream_patch"
    count=$((count + 1))
done

git apply --check "$PATCH_FILE" >/dev/null
echo "upstream patches applied: $count"
echo "wed watermark patch: zero-fuzz git apply check ok"
