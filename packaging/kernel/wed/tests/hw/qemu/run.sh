#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Run on Oracle or CI. Never load this module into the host kernel.
set -eu
linux=$(realpath "${1:?path to the tests/qemu/kernel.sh guest}")
cd "$(dirname "$0")"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
eth=drivers/net/ethernet/mediatek
pub=include/linux/soc/mediatek
module=$out/$eth
mkdir -p "$module" "$out/$pub"
cp "$linux/$pub/mtk_wed.h" "$out/$pub/"
cp "$linux/$eth/"*.h "$linux/$eth/"*.c "$linux/$eth/Makefile" mock.c "$module/"
# Keep all guest headers pristine. Compile the same overlay as the product.
python3 ../../../install.py --linux "$out"
(cd .. && python3 extract.py "$linux" "$out")
# The extractor checks the pinned source and header digests before use.
{
    printf 'static void\n'
    sed -n '/^mtk_wed_set_ext_int(/,/^}/p' "$out/reference.h"
    printf 'static u32\n'
    sed -n '/^mtk_wed_irq_get(/,/^}/p' "$out/reference.h"
    printf 'static void\n'
    sed -n '/^mtk_wed_irq_set_mask(/,/^}/p' "$out/reference.h"
} > "$module/original.h"
cat > "$module/Makefile" <<'RULES'
ccflags-y += -DCONFIG_NET_MEDIATEK_SOC_WED=1 -Werror -I$(src)/../../../../include
ccflags-y += -include $(src)/../../../../include/linux/soc/mediatek/mtk_wed.h
include $(src)/wed_rs/wed.mk
obj-m := wed_irq_test.o
wed_irq_test-y := mock.o mtk_wed_ops.o $(mtk_eth-y)
RULES
version=$(cargo -V)
printf '%s\n' "$version"
case $version in *huacnlee/cargo*) ;; *) exit 1 ;; esac
# shellcheck source=/dev/null
. ../../qemu/rust.sh
flags=$(wed_guest_flags "$linux")
printf 'wed_rustc += %s\n' "$flags" >> "$module/Makefile"
make -C "$linux" ARCH=arm64 W=1 M="$module" modules
wed_check_rust_object "$linux" "$module/wed_rs/core.o"
cc -O2 -static -Wall -Werror init.c -o "$out/init"
../../qemu/boot.sh "$linux" "$module/wed_irq_test.ko" "$out/init" WED-IRQ-PASS
