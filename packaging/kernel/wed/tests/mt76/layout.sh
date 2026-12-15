#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Read the two completed integration builds without executing a kernel module.
set -eu
pair=$(realpath "${1:?completed tests/integration/build.sh directory}")
cd "$(dirname "$0")"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
for config in c rust; do
    if [ "$config" = c ]; then
        src=linux mt=mt76 bp=backports
    else
        src=candidate mt=radio bp=wireless
    fi
    obj=$out/$config
    mkdir "$obj"
    cp layout.c "$obj/"
    printf '%s\n' 'obj-m := layout.o' > "$obj/Makefile"
    bp=$pair/$bp
    make -s -C "$pair/$config" ARCH=arm64 M="$obj" \
        NOSTDINC_FLAGS="-I$pair/$mt -I$pair/$src/drivers/net/ethernet/mediatek -I$bp/backport-include/uapi -I$bp/backport-include -I$bp/include/uapi -I$bp/include -include backport/autoconf.h -include backport/backport.h -DCONFIG_MT798X_WMAC -DCONFIG_MAC80211_MESH" \
        layout.o
    nm -S -t d "$obj/layout.o" > "$obj/symbols"
    awk '$4 ~ /^bytes_/ { sub(/^bytes_/, "", $4); print $4, $2+0 }' "$obj/symbols" | sort > "$obj/layout"
    test "$(wc -l < "$obj/layout")" -eq 28
done
printf '%-26s %9s %9s\n' type C Rust
join "$out/c/layout" "$out/rust/layout" | awk '{printf "%-26s %9d %9d\n", $1, $2, $3}'
