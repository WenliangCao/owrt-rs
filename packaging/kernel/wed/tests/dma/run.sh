#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Oracle or CI. The Linux source directory is read-only throughout the replay.
set -eu
linux=$(cd "${1:?OpenWrt patched Linux 6.12.112 source path required}" && pwd)
cd "$(dirname "$0")"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
mtk=$linux/drivers/net/ethernet/mediatek
python3 extract.py "$linux" "$out"
python3 ../../regs.py "$mtk/mtk_wed_regs.h" > "$out/regs.rs"
cp wrapper.rs "$out/"
cp -R ../../dma "$out/"
case ${2:-} in
    '') set -- ;;
    --rust-asan) set -- -Zsanitizer=address ;;
    *) echo 'Unexpected argument' >&2; exit 2 ;;
esac
version=$(cargo -V)
printf '%s\n' "$version"
case $version in *huacnlee/cargo*) ;; *) exit 1 ;; esac
rustc --edition=2024 --crate-type=lib --emit=obj -C panic=abort -C opt-level=2 \
    -D warnings "$@" "$out/wrapper.rs" -o "$out/wrapper.o"
cc -std=gnu11 -O2 -Wall -Werror -fno-strict-aliasing -I"$mtk" -I"$out" -I../../dma \
    -fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer \
    replay.c "$out/wrapper.o" -o "$out/replay"
ASAN_OPTIONS=detect_leaks=1:quarantine_size_mb=32 "$out/replay"
