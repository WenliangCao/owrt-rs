#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# ARM64 Oracle or CI with the tests/qemu/kernel.sh guest. The input mt76 tree
# must contain the OpenWrt package patches but none of the WED overlay patches.
set -eu
linux=$(realpath "${1:?ARM64 guest tree}")
mt=$(realpath "${2:?mt76 tree before patch 920}")
cd "$(dirname "$0")"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
grep -qx CONFIG_PAGE_POOL=y "$linux/.config"
cp -R "$mt" "$out/candidate"
for patch in ../../../mt76/920-*.patch ../../../mt76/921-*.patch; do
    patch --quiet --batch -d "$out/candidate" --fuzz=0 -p1 < "$patch"
done
cp -R "$out/candidate" "$out/direct"
for patch in ../../../mt76/optional/922-*.patch; do
    patch --quiet --batch -d "$out/direct" --fuzz=0 -p1 < "$patch"
done
cc -O2 -static -Wall -Werror init.c -o "$out/init"
for mode in baseline candidate direct; do
    src=$mt
    if [ "$mode" != baseline ]; then src=$out/$mode; fi
    dir=$out/module-$mode
    mkdir "$dir"
    cp ../fixture.h "$dir/"
    cp mock.c "$dir/wed_rx_test.c"
    python3 ../extract.py "$linux" "$mt" "$src" "$dir"
    cat > "$dir/Makefile" <<'RULES'
obj-m := wed_rx_test.o
ccflags-y += -DCONFIG_NET_MEDIATEK_SOC_WED=1 -Werror
RULES
    make -s -C "$linux" ARCH=arm64 M="$dir" modules
    ../../qemu/boot.sh "$linux" "$dir/wed_rx_test.ko" "$out/init" WED-MT76-PASS
done
