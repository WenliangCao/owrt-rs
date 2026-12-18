#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Compiles the untouched driver logic and production bridge with common I/O.
set -eu
linux=$(cd "${1:?path to OpenWrt patched linux-6.12.112}" && pwd)
cd "$(dirname "$0")"
mtk=$linux/drivers/net/ethernet/mediatek
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
(cd "$mtk" && sha256sum -c - <<'DIGEST'
ef8088b270bf3464909a69754f6b69b2575fe217ffd259d1103b5297352f3a00  mtk_wed_debugfs.c
462247b61283179486ed3ada7e0120089e02c4ee5ea7b0f627ffb359a9bb54e3  mtk_wed_regs.h
a6a6aaf0adc608bb9814ba0cc48395c0af10c678ca5c093eca0c44bd1b403869  mtk_wed.h
DIGEST
)
(cd "$linux" && sha256sum -c - <<'DIGEST'
4abd4da5c5950c88ed55089e4a983e1160d8e5405123a277181b0aa7d321f11e  include/linux/soc/mediatek/mtk_wed.h
DIGEST
)
# Keep both sources intact apart from includes. Supply the real types,
# accessors and constants and shim the kernel API in the test translation unit.
api=$linux/include/linux/soc/mediatek/mtk_wed.h
{
    sed -n '/^#define MTK_WED_TX_QUEUES/,/^struct mtk_wed_ops {/{ /^struct mtk_wed_ops {/!p; }' "$api"
    sed -n '/^struct mtk_eth;/,/^static inline u32 mtk_wed_get_pcie_base/{ /^static inline u32 mtk_wed_get_pcie_base/!p; }' "$mtk/mtk_wed.h"
    echo '#endif'
} > "$out/types.inc"
sed '/^#include /d' "$mtk/mtk_wed_debugfs.c" > "$out/reference.inc"
sed '/^#include /d' ../../debug/bridge.c > "$out/bridge.inc"
python3 ../../regs.py "$mtk/mtk_wed_regs.h" > "$out/regs.rs"
mkdir "$out/debug"
cp ../../debug/*.rs "$out/debug/"
printf '#![no_std]\n#[allow(dead_code,non_snake_case)] mod regs;\nmod debug;\n' > "$out/driver.rs"
observer=
case ${2:-} in
    '') set -- ;;
    --observer) observer=$(realpath "${3:?path to tools/wed-bench}"); set -- ;;
    --rust-asan) set -- -Zsanitizer=address ;;
    *) echo 'Unexpected argument' >&2; exit 2 ;;
esac
version=$(cargo -V)
printf '%s\n' "$version"
case $version in *huacnlee/cargo*) ;; *) exit 1 ;; esac
rustc --edition=2024 --crate-type=lib --emit=obj -Dwarnings -C panic=abort -C opt-level=2 \
    "$@" "$out/driver.rs" -o "$out/driver.o"
cc -std=gnu11 -O2 -Wall -Werror -pthread -I"$out" -I"$mtk" -fsanitize=address,undefined \
    -fno-sanitize-recover=all -fno-omit-frame-pointer fixture.c "$out/driver.o" -o "$out/check"
if [ -n "$observer" ]; then
    cd "$out"
    ./check --export-views
    python3 "$observer/check_views.py" "$out"
else
    "$out/check"
fi
