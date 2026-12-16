#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
linux=$(realpath "${1:?ARM64 debug guest kernel from tests/qemu/kernel.sh}")
mt=$(realpath "${2:?OpenWrt-patched mt76 before WED overlays}")
cd "$(dirname "$0")"
(cd "$mt" && sha256sum --quiet --check -) < ../../../mt76.sha256
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
cc -O2 -static -Wall -Werror init.c -o "$out/init"
cp -R "$mt" "$out/candidate"
for patch in ../../../mt76/920-*.patch ../../../mt76/921-*.patch; do
    patch --quiet --batch -d "$out/candidate" --fuzz=0 -p1 < "$patch"
done
for mode in baseline candidate; do
    src=$mt
    if [ "$mode" = candidate ]; then src=$out/candidate; fi
    dir=$out/module-$mode
    mkdir "$dir"
    cp mock.c "$dir/wed_recovery.c"
    python3 extract.py "$src" "$dir/callers.h"
    cat > "$dir/Makefile" <<'RULES'
obj-m := wed_recovery.o
ccflags-y += -DCONFIG_NET_MEDIATEK_SOC_WED=1 -DCONFIG_MT76_LEDS=1 -Werror
RULES
    make -s -C "$linux" ARCH=arm64 W=1 M="$dir" modules
    ../../qemu/boot.sh "$linux" "$dir/wed_recovery.ko" "$out/init" WED-RECOVERY-PASS
done
