#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Exercise the real Linux DMA API, IRQ, tasklet and lock primitives in virt.
set -eu
linux=$(realpath "${1:?path to ARM64 kernel built by tests/qemu/kernel.sh}")
cd "$(dirname "$0")"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
mtk=$linux/drivers/net/ethernet/mediatek
mkdir -p "$out/wed_rs/wo/tests"
cp mock.c "$mtk/mtk_wed.h" "$mtk/mtk_wed_wo.h" "$mtk/mtk_wed_regs.h" "$out/"
cp ../../*.rs ../../bridge.[ch] "$out/wed_rs/wo/"
cp ../wrapper.rs "$out/wed_rs/wo/tests/"
cat > "$out/Makefile" <<'RULES'
ccflags-y += -DCONFIG_NET_MEDIATEK_SOC_WED=1 -Werror
obj-m := wed_wo_test.o
wed_wo_test-y := mock.o rust.o
RULES
verify_cargo() {
    version=$(cargo -V)
    printf '%s\n' "$version"
    case $version in *huacnlee/cargo*) ;; *) exit 1 ;; esac
}
verify_cargo
# shellcheck source=/dev/null
. ../../../tests/qemu/rust.sh
flags=$(wed_guest_flags "$linux")
# shellcheck disable=SC2086 # Space-separated flags from the pinned guest configuration.
rustc $flags --edition=2024 --crate-type=lib --emit=obj --target aarch64-unknown-none-softfloat \
    -Dwarnings -C panic=abort -C opt-level=2 -C force-frame-pointers=yes \
    -C force-unwind-tables=no -C no-redzone=yes -C relocation-model=static \
    "$out/wed_rs/wo/tests/wrapper.rs" -o "$out/rust.o_shipped"
wed_check_rust_object "$linux" "$out/rust.o_shipped"
make -C "$linux" ARCH=arm64 W=1 M="$out" modules
cc -O2 -static -Wall -Werror init.c -o "$out/init"
verify_cargo
../../../tests/qemu/boot.sh "$linux" "$out/wed_wo_test.ko" "$out/init" WED-WO-PASS
