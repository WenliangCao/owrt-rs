#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# A pair of *source* builds. Do not edit an existing build or its kernel.
set -euo pipefail
export LC_ALL=C
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# != 3 || ($3 != c && $3 != rust) ]]; then
    echo "usage: $0 openwrt-981c978e.tar.gz NEW_TREE c|rust" >&2
    exit 2
fi
input=$(realpath "$1")
out=$2
[[ ! -e $out && ! -L $out ]] || { echo "expected a new build tree" >&2; exit 1; }
check() {
    printf '%s  %s\n' "$1" "$2" | sha256sum --strict -c -
}
check b17aacd2ee31faf64c1d8d99bdb194ae1a4ff68e008ca4f6a504a9985b134174 "$input"
patch=$here/../../mt76/patches/910-wifi-mt76-flush-orphaned-rx-amsdu-on-wed-poll-complete.patch
check 6ae329272cdfef623f402386a0e31da429df886430b90020e04c397c167d4d9c "$patch"

tmp=$(mktemp -d -- "$(dirname "$out")/.ppe-source.XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
tar -xzf "$input" --strip-components=1 -C "$tmp"
cp "$here/ax3000t.config" "$tmp/.config"
cp "$patch" "$tmp/package/kernel/mt76/patches/"
board=$tmp/target/linux/mediatek

# OpenWrt remaps KCFLAGS, not KAFLAGS. ARM64 links assembler DWARF
# into its vDSO before stripping; an absolute directory changes both
# GNU build IDs and the final compressed FIT, even in a clean C rebuild.
cat >> "$tmp/include/kernel.mk" <<'MAKE'

KERNEL_MAKE_FLAGS += KAFLAGS="$(call iremap,$(BUILD_DIR),$(notdir $(BUILD_DIR)))"
MAKE

# The external mt7915e recipe bypasses mt7915/Kconfig. Keep its actual
# in-tree dependency in both builds without enabling a second Wi-Fi driver.
cp "$here/997-mt7915e-external.patch" "$board/patches-6.12/"
mt76=$tmp/package/kernel/mt76/Makefile
sed -i '/^  TITLE:=MediaTek MT7915e wireless driver$/a\  KCONFIG+=CONFIG_MT7915E_EXTERNAL=y' "$mt76"
grep -qxF '  KCONFIG+=CONFIG_MT7915E_EXTERNAL=y' "$mt76"

# Same AN8855 stock-layout inputs on both arms as the repository's
# ImageBuilder transform. The populated AN8855 at mdio address 1 stays on.
cat >> "$board/dts/mt7981b-xiaomi-mi-router-ax3000t.dts" <<'DTS'

&switch {
	status = "disabled";
};

&{/chosen} {
	bootargs-append = " loglevel=4";
};
DTS

if [[ $3 == rust ]]; then
    ppe=$board/owrt-ppe
    mkdir -p "$ppe/src"
    cp "$here"/../src/*.rs "$ppe/src/"
    cp "$here"/../*.{h,c,mk,lds,sha256} "$here/../stage.sh" "$ppe/"
    cp "$here/filogic.mk" "$ppe/build.inc"
    (cd "$ppe" && sha256sum *.h *.c *.mk *.lds *.sha256 src/*.rs stage.sh build.inc > MANIFEST)
    sed -i '/^$(eval $(call BuildTarget))$/i include $(TOPDIR)/target/linux/mediatek/owrt-ppe/build.inc' "$board/Makefile"
    grep -qxF 'include $(TOPDIR)/target/linux/mediatek/owrt-ppe/build.inc' "$board/Makefile"
fi
# OpenWrt's toplevel.mk treats *any* exported SDK as SDK mode and skips
# Linux package metadata. STAGING_DIR also redirects the host prerequisites.
cat > "$tmp/make-ax3000t" <<'MAKE'
#!/bin/sh
set -eu
cd "$(dirname "$0")"
unset SDK IB ARCH CROSS_COMPILE STAGING_DIR
exec make "$@"
MAKE
chmod +x "$tmp/make-ax3000t"
mv -Tn -- "$tmp" "$out"
[[ ! -d $tmp ]]
trap - EXIT
"$out/make-ax3000t" defconfig
while IFS= read -r setting; do
    grep -qxF "$setting" "$out/.config" || { echo "missing $setting" >&2; exit 1; }
done < "$here/ax3000t.config"
printf 'AX3000T AN8855 stock-layout PPE=%s source tree: %s\n' "$3" "$out"
