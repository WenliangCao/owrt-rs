#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# ARM64 Oracle or CI with the tests/qemu/kernel.sh guest. The input mt76 tree
# must contain the OpenWrt package patches but none of the WED overlay patches.
set -eu
linux=$(realpath "${1:?ARM64 guest tree}")
mt=$(realpath "${2:?mt76 tree before WED overlay}")
cd "$(dirname "$0")"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
grep -qx CONFIG_PAGE_POOL=y "$linux/.config"
# Build the exact optional reader against the same queues as the test.
cp "$mt/debugfs.c" "$out/"
../apply-diagnostic.sh "$out" "$out"
sed -n '/^static unsigned int mt76_page_pool_dma_pages/,/^static int mt76_rx_queues_read/{
    /^static int mt76_rx_queues_read/!p
}' "$out/debugfs.c" > "$out/snapshot.h"
cp -R "$mt" "$out/candidate"
for patch in ../../../mt76/*.patch; do
    patch --quiet --batch -d "$out/candidate" --fuzz=0 -p1 < "$patch"
done
cp -R "$out/candidate" "$out/direct"
for patch in ../../../mt76/optional/922-*.patch; do
    patch --quiet --batch -d "$out/direct" --fuzz=0 -p1 < "$patch"
done
# Keep this research variant out of both install.py profiles.
cp -R "$out/direct" "$out/repost"
patch --quiet --batch -d "$out/repost" --fuzz=0 -p1 < repost.patch
cp -R "$out/repost" "$out/copybreak"
patch --quiet --batch -d "$out/copybreak" --fuzz=0 -p1 < copybreak.patch
# Bound each boot to five module lifecycles even under host contention.
for coherent in 0 1; do
    mkdir "$out/$coherent"
    cc -O2 -static -Wall -Werror -DCOHERENT=$coherent init.c -o "$out/$coherent/init"
done
for mode in baseline candidate direct repost copybreak; do
    src=$mt
    if [ "$mode" != baseline ]; then src=$out/$mode; fi
    dir=$out/module-$mode
    mkdir "$dir"
    cp ../fixture.h "$out/snapshot.h" "$dir/"
    cp mock.c "$dir/wed_rx_test.c"
    python3 ../extract.py "$linux" "$mt" "$src" "$dir"
    cat > "$dir/Makefile" <<'RULES'
obj-m := wed_rx_test.o
ccflags-y += -DCONFIG_NET_MEDIATEK_SOC_WED=1 -Werror
RULES
    make -s -C "$linux" ARCH=arm64 M="$dir" modules
    for coherent in 0 1; do
        if [ "$mode" = copybreak ]; then
            WED_INIT_ARG=copybreak ../../qemu/boot.sh "$linux" "$dir/wed_rx_test.ko" "$out/$coherent/init" WED-COPY-PASS
            WED_INIT_ARG=boundary ../../qemu/boot.sh "$linux" "$dir/wed_rx_test.ko" "$out/$coherent/init" WED-BOUNDARY-PASS
            continue
        fi
        ../../qemu/boot.sh "$linux" "$dir/wed_rx_test.ko" "$out/$coherent/init" WED-MT76-PASS
        if [ "$mode" = baseline ] || [ "$mode" = repost ]; then
            WED_INIT_ARG=held ../../qemu/boot.sh "$linux" "$dir/wed_rx_test.ko" "$out/$coherent/init" WED-HELD-PASS
        fi
        if [ "$mode" = direct ]; then
            WED_INIT_ARG=factors ../../qemu/boot.sh "$linux" "$dir/wed_rx_test.ko" "$out/$coherent/init" WED-FACTORS-PASS
        fi
    done
done
