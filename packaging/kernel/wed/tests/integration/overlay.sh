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
    tar -C "$pair/$src" -cf - -T "$src.list" | tar -C "$src" -xf -
done
overlay() { python3 "$root/install.py" --linux linux --mt76 mt76 "$@"; }
snapshot() { find linux mt76 -type f -print0 | sort -z | xargs -0 sha256sum; }
overlay
snapshot > default
# Hold the two capacities fixed and vary just the mt76 representation.
# A radio built with the other profile must fail before probe, including
# when the kernel has stripped module version checks.
profile=linux/include/linux/soc/mediatek/wed_profile.h
for ring in 512 1024 1536; do
    for npkt in 4096 8192 12288; do
        for direct in 0 1; do
            options=(--ring "$ring" --npkt "$npkt")
            if (( direct )); then options+=(--compact); fi
            overlay "${options[@]}"
            suffix=_wed_rs_v2_${ring}_${npkt}_${direct}
            grep -Fxq "#define MTK_WED_ABI(name) name##$suffix" "$profile"
            if grep -q 'mt76_wed_direct_rx' mt76/mt76.h; then
                [[ $direct == 1 ]]
            else
                [[ $direct == 0 ]]
            fi
        done
    done
done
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
