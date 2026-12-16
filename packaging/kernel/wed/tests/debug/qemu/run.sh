#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Oracle ARM64, unprivileged. The supplied kernel must be the disposable
# QEMU build from tests/qemu/kernel.sh, never a running host or a product kernel.
set -eu
linux=$(cd "${1:?QEMU test kernel path required}" && pwd)
cd "$(dirname "$0")"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
mtk=$linux/drivers/net/ethernet/mediatek
../run.sh "$linux"
mkdir -p "$out/wed_rs/debug" "$out/debug"
cp "$mtk/mtk_wed.h" "$mtk/mtk_wed_regs.h" "$mtk/mtk_wed_debugfs.c" mock.c "$out/"
mkdir -p "$out/wed_rs/wo"
cp ../../../wo/bridge.h "$out/wed_rs/wo/"
cp ../../../bridge.h "$out/wed_rs/"
cp ../../../debug/bridge.c "$out/wed_rs/debug/"
cp ../../../debug/*.rs "$out/debug/"
python3 ../../../regs.py "$mtk/mtk_wed_regs.h" > "$out/regs.rs"
printf '#![no_std]\n#[allow(dead_code,non_snake_case)] mod regs;\nmod debug;\n' > "$out/driver.rs"
cat > "$out/Makefile" <<'RULES'
# Expose WED types in this isolated test guest. No Ethernet driver is loaded.
ccflags-y += -DCONFIG_NET_MEDIATEK_SOC_WED=1 -Werror
CFLAGS_mtk_wed_debugfs.o += -Dmtk_wed_hw_add_debugfs=original_add_debugfs
obj-m := wed_mock.o
wed_mock-y := mock.o mtk_wed_debugfs.o wed_rs/debug/bridge.o debug_rust.o
RULES
version=$(cargo -V)
printf '%s\n' "$version"
case $version in *huacnlee/cargo*) ;; *) exit 1 ;; esac
# shellcheck source=/dev/null
. ../../qemu/rust.sh
flags=$(wed_guest_flags "$linux")
# shellcheck disable=SC2086 # Space-separated flags from the pinned guest configuration.
rustc $flags --edition=2024 --crate-type=lib --emit=obj --target aarch64-unknown-none-softfloat \
    -Dwarnings -C panic=abort -C opt-level=2 -C force-frame-pointers=yes -C force-unwind-tables=no \
    -C no-redzone=yes -C relocation-model=static "$out/driver.rs" -o "$out/debug_rust.o_shipped"
wed_check_rust_object "$linux" "$out/debug_rust.o_shipped"
make -C "$linux" ARCH=arm64 W=1 M="$out" modules
size "$out/mtk_wed_debugfs.o" "$out/debug_rust.o" "$out/wed_rs/debug/bridge.o"
cc -O2 -static -Wall -Werror init.c -o "$out/init"
../../qemu/boot.sh "$linux" "$out/wed_mock.ko" "$out/init" WED-DEBUGFS-PASS
