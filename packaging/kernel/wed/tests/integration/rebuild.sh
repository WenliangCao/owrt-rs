#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Rebuild from the regenerated overlay, independently of the Kbuild cache.
# Retain the relative input name because rustc can encode it in the object.
set -euo pipefail
export LC_ALL=C RUSTUP_TOOLCHAIN=1.100.1
cargo -V | grep -F huacnlee/cargo
rustc -V | grep -F 'rustc 1.100.1 '
expected=$(realpath "${1:?regenerated Linux overlay}")
tree=$(realpath "${2:?OpenWrt tree}")
linux=$(realpath "$tree"/build_dir/target-*/linux-mediatek_filogic/linux-6.12.112)
ld=$(realpath "$tree"/staging_dir/toolchain-*/bin/aarch64-openwrt-linux-musl-ld)
src=drivers/net/ethernet/mediatek
obj=$linux/$src/wed_rs/core.o
grep -Fxq CONFIG_DEBUG_FS=y "$linux/.config"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
cd "$out"
mkdir -p "$src"
cp -R "$expected/$src/wed_rs" "$src/"
make -s -f - src="$src" LD="$ld" CONFIG_DEBUG_FS=y replay <<'RULES'
include $(src)/wed_rs/wed.mk
replay: $(src)/wed_rs/lib.rs
	$(wed_rustc) $< -o raw.o
	$(LD) -r -T $(src)/wed_rs/sections.lds raw.o -o replay.o
RULES
cmp replay.o "$obj"
sha256sum "$obj"
echo WED-REBUILD-PASS
