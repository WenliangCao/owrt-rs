#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Create a disposable OpenWrt source tree, never modify an existing one.
set -euo pipefail
export LC_ALL=C
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# != 3 || ($3 != c && $3 != rust) ]]; then
    echo "usage: $0 openwrt-981c978e.tar.gz NEW_TREE c|rust" >&2
    exit 2
fi
input=$(realpath "$1")
out=$(realpath -m "$2")
[[ ! -e $2 && ! -L $2 ]] || { echo "expected a new build tree" >&2; exit 1; }

check() {
    printf '%s  %s\n' "$1" "$2" | sha256sum --strict -c -
}
check b17aacd2ee31faf64c1d8d99bdb194ae1a4ff68e008ca4f6a504a9985b134174 "$input"
patch=$here/../../mt76/patches/910-wifi-mt76-flush-orphaned-rx-amsdu-on-wed-poll-complete.patch
check 6ae329272cdfef623f402386a0e31da429df886430b90020e04c397c167d4d9c "$patch"

tmp=$(mktemp -d -- "$(dirname "$out")/.fe-source.XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
tar -xzf "$input" --strip-components=1 -C "$tmp"
cp "$here/ax3000t.config" "$tmp/.config"
cp "$patch" "$tmp/package/kernel/mt76/patches/"
board=$tmp/target/linux/mediatek

# KCFLAGS are remapped by OpenWrt, but ARM64 also links assembler DWARF
# into the vDSO. Remap both so clean rebuilds do not depend on path length.
cat >> "$tmp/include/kernel.mk" <<'MAKE'

KERNEL_MAKE_FLAGS += KAFLAGS="$(call iremap,$(BUILD_DIR),$(notdir $(BUILD_DIR)))"
MAKE

# Respect mt7915e's hidden Kconfig dependency even when using the external
# backports driver, without compiling a duplicate in-tree mt7915 driver.
cp "$here/997-mt7915e-external.patch" "$board/patches-6.12/"
mt76=$tmp/package/kernel/mt76/Makefile
sed -i '/^  TITLE:=MediaTek MT7915e wireless driver$/a\  KCONFIG+=CONFIG_MT7915E_EXTERNAL=y' "$mt76"
grep -qxF '  KCONFIG+=CONFIG_MT7915E_EXTERNAL=y' "$mt76"

# AN8855 on address 1; preserve the stock partition layout, not U-Boot mod.
cat >> "$board/dts/mt7981b-xiaomi-mi-router-ax3000t.dts" <<'DTS'

&switch {
	status = "disabled";
};

&{/chosen} {
	bootargs-append = " loglevel=4";
};
DTS

if [[ $3 == rust ]]; then
    fe=$board/owrt-fe
    mkdir -p "$fe/src"
    # The candidate, including its source approval files, is copied only
    # once. No reference driver, build products, fixtures or logs travel.
    shopt -s nullglob
    payload=("$here"/../*.{h,c,mk,sha256,lds,awk,patch} "$here"/../stage.sh "$here"/../src/*.rs)
    for f in "${payload[@]}"; do
        [[ -f $f && ! -L $f ]] || exit 1
        if [[ $f == */src/* ]]; then
            cp -p "$f" "$fe/src/"
        else
            cp -p "$f" "$fe/"
        fi
    done
    [[ -x $fe/stage.sh && -s $fe/src/lib.rs ]]
    cp "$here/filogic.mk" "$fe/build.inc"
    (cd "$fe" && sha256sum *.{h,c,mk,sha256,lds,awk,patch} stage.sh src/*.rs build.inc > MANIFEST)
    sed -i '/^$(eval $(call BuildTarget))$/i include $(TOPDIR)/target/linux/mediatek/owrt-fe/build.inc' "$board/Makefile"
    grep -qxF 'include $(TOPDIR)/target/linux/mediatek/owrt-fe/build.inc' "$board/Makefile"
fi

# SDK/IB select incompatible modes; ARCH/CROSS_COMPILE/STAGING_DIR from the
# caller would select the wrong source-build toolchain. A caller cannot turn
# the unmodified C arm into a Rust build by exporting OWRT_FE.
cat > "$tmp/make-ax3000t" <<'MAKE'
#!/bin/sh
set -eu
cd "$(dirname "$0")"
unset SDK IB ARCH CROSS_COMPILE STAGING_DIR OWRT_FE OWRT_PPE OWRT_WED
for arg in "$@"; do
    case "$arg" in
        OWRT_FE=*|OWRT_PPE=*|OWRT_WED=*)
            echo "driver selectors are fixed by prepare.sh" >&2
            exit 2
            ;;
    esac
done
exec make "$@"
MAKE
chmod +x "$tmp/make-ax3000t"
"$tmp/make-ax3000t" defconfig
while IFS= read -r setting; do
    grep -qxF "$setting" "$tmp/.config" || { echo "missing $setting" >&2; exit 1; }
done < "$here/ax3000t.config"
mv -Tn -- "$tmp" "$out"
[[ ! -d $tmp ]]
trap - EXIT
printf 'AX3000T AN8855 stock-layout FE=%s source tree: %s\n' "$3" "$out"
