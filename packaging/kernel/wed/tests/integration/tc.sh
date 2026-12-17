#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Build a test-only module, leaving product source and boot images intact.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
tree=$(realpath "$1")
linux=$(realpath "$tree"/build_dir/target-*/linux-mediatek_filogic/linux-6.12.112)
mtk=$(realpath "$linux"/drivers/net/*/mediatek/mtk_wed.c)
mtk=${mtk%/*}
out=$(realpath "$2")
cd "$out"
cp "$here/tc.c" "$here/../../bridge.h" "$here/../../offload.rs" .
ref=$mtk/mtk_wed.c
echo "54e78000e22ef94cfa0ff213d87679761cebf6e2905cf7f725e2ae77fe38680b  $ref" | sha256sum -c -
{
    sed -n '/^struct mtk_wed_flow_block_priv {/,/^};/p' "$ref"
    for name in setup_tc_block_cb setup_tc_block setup_tc; do
        echo 'static int'
        sed -n "/^mtk_wed_$name(/,/^}/p" "$ref"
    done
    sed -n '/^\/\* ABI constants/,/^void wed_linux_ppe_rx(/{ /^void wed_linux_ppe_rx(/!p; }; /^struct tc_binding {/,/^static const struct mtk_wed_ops ops =/{ /^static const struct mtk_wed_ops ops =/!p; }' "$here/../../bridge.c"
} >tc.inc
printf '#![no_std]\ntype Raw = *mut core::ffi::c_void;\nmod offload;\n' >driver.rs
cargo -V | grep -F huacnlee/cargo
rustc --edition=2024 --crate-type=lib --emit=obj --target=aarch64-unknown-none-softfloat \
    -Dwarnings -Cpanic=abort -Copt-level=2 -Cforce-frame-pointers=yes -Cforce-unwind-tables=no \
    -Cno-redzone=yes -Crelocation-model=static driver.rs -o all.o
# Keep the actual TC entry points. No RX path or hardware registers are needed.
ld -r --gc-sections -u wed_rs_setup_tc -u wed_rs_tc_command all.o -o dispatch.o_shipped
cat >Makefile <<RULES
ccflags-y += -I$mtk -Werror
obj-m := wed_tc.o
wed_tc-y := tc.o dispatch.o
RULES
export STAGING_DIR=$tree/staging_dir
cross=$(realpath "$tree"/staging_dir/toolchain-*/bin)/aarch64-openwrt-linux-musl-
make -s -C "$linux" ARCH=arm64 CROSS_COMPILE="$cross" M="$out" modules
