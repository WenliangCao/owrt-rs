#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
work=$(realpath "${1:?newly prepared build directory}"); goal=${2:?make goal}
case "$goal" in
  tools/install|toolchain/install|target/linux/compile|package/kernel/mt76/compile|package/compile|package/install|target/install) ;;
  *) exit 2 ;;
esac
test "$(cat "$work/prepared-tree.path")" = "$work/rust"
cargo -V | grep -F huacnlee/cargo
rustc -V | grep -F 'rustc 1.100.1 '
log="$work/rust-${goal//\//-}.log"
echo "$(date -u +%FT%TZ) $goal"
df -h "$work"
if ! make -C "$work/rust" -j$(( $(nproc) + 1 )) "$goal" V=s >"$log" 2>&1; then
    tail -100 "$log" >&2
    exit 1
fi
cat "$work/prepared-tree.source" > "$work/completed-${goal//\//-}.sha"
echo "$(date -u +%FT%TZ) PASS: $goal"
