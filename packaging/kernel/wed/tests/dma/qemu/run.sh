#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Oracle ARM64 or CI with the disposable tests/qemu/kernel.sh guest.
set -eu
linux=$(realpath "${1:?QEMU test kernel path}")
cd "$(dirname "$0")"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
mtk=$linux/drivers/net/ethernet/mediatek
mkdir -p "$out/wed_rs"
cp mock.c ../fixture.h "$mtk/mtk_wed_regs.h" "$out/"
# Same two internal owner fields as the production overlay. The guest does
# not expose any modified headers to its other modules.
sed 's/struct mtk_wed_buf \*pages;/struct page *first;/' \
    "$linux/include/linux/soc/mediatek/mtk_wed.h" > "$out/public-wed.h"
sed 's@<linux/soc/mediatek/mtk_wed.h>@"public-wed.h"@' \
    "$mtk/mtk_wed.h" > "$out/mtk_wed.h"
cp -R ../../../dma "$out/wed_rs/"
python3 ../../../regs.py "$mtk/mtk_wed_regs.h" > "$out/wed_rs/regs.rs"
cp ../wrapper.rs "$out/wed_rs/"
cat > "$out/Makefile" <<'RULES'
ccflags-y += -DCONFIG_NET_MEDIATEK_SOC_WED=1 -Werror
obj-m := wed_dma_test.o
wed_dma_test-y := mock.o rust.o
RULES
version=$(cargo -V)
printf '%s\n' "$version"
case $version in *huacnlee/cargo*) ;; *) exit 1 ;; esac
# shellcheck source=/dev/null
. ../../qemu/rust.sh
flags=$(wed_guest_flags "$linux")
# shellcheck disable=SC2086 # Space-separated flags from the pinned guest configuration.
rustc $flags --edition=2024 --crate-type=lib --emit=obj --target aarch64-unknown-none-softfloat \
    -Dwarnings -C panic=abort -C opt-level=2 -C force-frame-pointers=yes \
    -C force-unwind-tables=no -C no-redzone=yes -C relocation-model=static \
    "$out/wed_rs/wrapper.rs" -o "$out/rust.o_shipped"
wed_check_rust_object "$linux" "$out/rust.o_shipped"
make -C "$linux" ARCH=arm64 W=1 M="$out" modules
cc -O2 -static -Wall -Werror init.c -o "$out/init"
../../qemu/boot.sh "$linux" "$out/wed_dma_test.ko" "$out/init" WED-DMA-PASS
