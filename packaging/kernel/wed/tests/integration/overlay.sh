#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
root=$(realpath "$(dirname "$0")/../..")
pair=$(realpath "${1:?prepared directory}")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
for src in linux mt76; do
    mkdir "$src"
    awk '{print $2}' "$root/$src.sha256" > "$src.list"
    if [[ $src == linux ]]; then echo drivers/net/ethernet/mediatek/mtk_wed_regs.h >> linux.list; fi
    tar -C "$pair/$src" -cf - -T "$src.list" | tar -C "$src" -xf -
done
overlay() { python3 "$root/install.py" --linux linux --mt76 mt76 "$@"; }
snapshot() { find linux mt76 -type f -print0 | sort -z | xargs -0 sha256sum; }
overlay
snapshot > default
for round in 1 2; do
    overlay --compact --ring 512 --npkt 4096
    grep -q 'mt76_wed_direct_rx' mt76/mt76.h
    grep -q 'RING_SIZE 512$' linux/include/linux/soc/mediatek/wed_profile.h
    snapshot > "compact.$round"
done
cmp compact.1 compact.2
overlay
snapshot > repeat
cmp default repeat
printf '\n/* unrecognized changes */\n' >> mt76/tx.c
snapshot > before
if overlay --compact --ring 512; then exit 1; fi
snapshot > after
cmp before after
echo WED-OVERLAY-PASS
