#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Create a disposable OpenWrt source tree, never modify an existing one.
set -euo pipefail
export LC_ALL=C
here=$(cd "$(dirname "$0")" && pwd)
if [[ ${3:-} != rust && ${3:-} != c ]] ||
   ! { [[ $# == 3 ]] ||
       [[ $# == 4 && $4 == --sdk-config ]] ||
       [[ $# == 6 && $4 == --sdk-config && $5 =~ ^--(ppe|wed|stack)$ ]]; }; then
    echo "usage: $0 openwrt-981c978e.tar.gz NEW_TREE c|rust [--sdk-config [--ppe|--wed|--stack PROVIDER_DIR]]" >&2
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

# Rebuild the full, resolved SDK Linux feature set when requested. A
# normal single-board defconfig omits transitive choices such as NETPOLL.
# Import a pinned text configuration, never SDK objects, module lists or
# its package ABI. Re-run olddefconfig in the patched source tree below.
if [[ ${4:-} == --sdk-config ]]; then
    sdk=$(realpath -e "${SDK:?point SDK at a disposable official Filogic SDK copy}")
    base=$sdk/build_dir/target-aarch64_cortex-a53_musl/linux-mediatek_filogic
    profile=$base/linux-6.12.112/.config
    check 8ff48edf1af6d91767d3e12e92589bfa977b2df172be5480b3af737b6cb43484 "$profile"
    cp "$profile" "$board/fe-sdk.config"
    cat >> "$tmp/.config" <<'CONFIG'
CONFIG_PACKAGE_kmod-netconsole=m
CONFIG_PACKAGE_kmod-nf-nathelper-pptp=m
CONFIG
    # Keep the external mt76 integration; the stock SDK did not have our
    # explicit Kconfig selector. OpenWrt will compute .vermagic from this
    # arm's own .config.set and, for Rust, the FE manifest.
    defaults=$tmp/include/kernel-defaults.mk
    awk '
        /^\t\$\(call Kernel\/SetNoInitramfs\)$/ {
            print "\tcp $(TOPDIR)/target/linux/mediatek/fe-sdk.config $(LINUX_DIR)/.config.set"
            print "\techo CONFIG_MT7915E_EXTERNAL=y >> $(LINUX_DIR)/.config.set"
            n++
        }
        { print }
        END { if (n != 1) exit 1 }
    ' "$defaults" > "$defaults.new"
    mv "$defaults.new" "$defaults"
fi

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

# Read only the pinned production inputs. No optional memory profiles,
# test drivers, prebuilt modules or uncommitted inputs enter this pair.
if [[ $# == 6 ]]; then
    stack=$board/owrt-stack
    mkdir "$stack"
    (
        cd "$6"
        shopt -s nullglob
        files=()
        if [[ $5 != --wed ]]; then
            files+=(ppe/*.{c,h,mk,lds,sha256} ppe/stage.sh ppe/src/*.rs)
        fi
        if [[ $5 != --ppe ]]; then
            files+=(wed/*.{c,h,mk,lds,rs,sha256} wed/install.py wed/regs.py wed/kernel.patch \
                wed/{debug,dma,hw,wo}/*.{c,h,rs} wed/mt76/*.patch)
        fi
        cp -p --parents "${files[@]}" "$stack"
    )
    cp "$here/companions.mk" "$stack/build.inc"
    (
        cd "$stack"
        find */ -type f -print0 | sort -z | xargs -0 sha256sum > PROVIDERS
        expected=$(awk -v mode="${5#--}" '$2 == mode {print $1}' "$here/companions.sha256")
        check "$expected" PROVIDERS
        sha256sum PROVIDERS build.inc > MANIFEST
    )
    if [[ $5 != --ppe ]]; then
        cp "$stack"/wed/mt76/*.patch "$tmp/package/kernel/mt76/patches/"
    fi
    sed -i '/^$(eval $(call BuildTarget))$/i include $(TOPDIR)/target/linux/mediatek/owrt-stack/build.inc' "$board/Makefile"
    grep -qxF 'include $(TOPDIR)/target/linux/mediatek/owrt-stack/build.inc' "$board/Makefile"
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
if [[ ${4:-} == --sdk-config ]]; then
    grep -qxF CONFIG_PACKAGE_kmod-netconsole=m "$tmp/.config"
    grep -qxF CONFIG_PACKAGE_kmod-nf-nathelper-pptp=m "$tmp/.config"
fi
mv -Tn -- "$tmp" "$out"
[[ ! -d $tmp ]]
trap - EXIT
printf 'AX3000T AN8855 stock-layout FE=%s source tree: %s\n' "$3" "$out"
