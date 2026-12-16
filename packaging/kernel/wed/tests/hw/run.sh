#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Run on Oracle or CI with a patched OpenWrt tree, without touching hardware.
set -eu
linux=$(cd "${1:?path to OpenWrt-patched linux-6.12.112}" && pwd)
cd "$(dirname "$0")"
mtk=$linux/drivers/net/ethernet/mediatek
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
python3 extract.py "$linux" "$out"
python3 ../../regs.py "$mtk/mtk_wed_regs.h" > "$out/regs.rs"
version=$(cargo -V)
printf '%s\n' "$version"
case $version in *huacnlee/cargo*) ;; *) exit 1 ;; esac
WED_FIXTURE=$out rustc --edition=2024 --crate-type=lib --emit=obj -C panic=abort \
    -C opt-level=2 -D warnings driver.rs -o "$out/driver.o"
cc -std=gnu11 -O2 -Wall -Werror -I"$mtk" -I"$out" -fsanitize=address,undefined \
    -fno-sanitize-recover=all -fno-omit-frame-pointer -Wl,--gc-sections fixture.c "$out/driver.o" -o "$out/test"
"$out/test"
