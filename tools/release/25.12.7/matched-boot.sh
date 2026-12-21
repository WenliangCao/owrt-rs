#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
s=$(realpath "${1:?repository}"); t=$(realpath "${2:?qualification directory}"); new=$(realpath "${3:?candidate root}"); bin=$(realpath "${4:?corresponding candidate sysupgrade}")
out="$t/matched"; mkdir -m700 "$out"; cd "$out"
mkdir -p observer/etc/rc.d
# Consumer identical to the serial-observed guest; only the transport differs.
sed 's,>/dev/console,>/dev/kmsg,' "$s/tools/release/25.12.7/guest-rc.sh" >observer/etc/rc.d/S99zz-qualify
chmod 755 observer/etc/rc.d/S99zz-qualify
b=sysupgrade-xiaomi_mi-router-ax3000t
imgs=("$t/stock.bin" "$t/old.bin" "$bin"); roots=("$t/stock" "$t/old" "$new"); labels=(stock-25.12.7 owrt-rs-v0.6.0 candidate)
for idx in 0 1 2; do
    name=${labels[$idx]}; root=${roots[$idx]}; test -x "$root/sbin/init"
    tar -xOf "${imgs[$idx]}" "$b/kernel" >"$name.fit"
    test "$(fdtget "$name.fit" /images/kernel-1 compression)" = lzma
    dumpimage -T flat_dt -p 0 -o "$name.kernel.lzma" "$name.fit" >/dev/null
    xz --format=lzma -dc "$name.kernel.lzma" >"$name.Image"
    # Both original modules and all user programs belong to THIS kernel.
    # No Filogic .ko ever enters the generic armsr VM or the runner.
    for dir in "$root" "$out/observer"; do
        (cd "$dir"; sudo find . -xdev -print0 | LC_ALL=C sort -z | sudo cpio --null --quiet -o -H newc --owner=0:0)
    done >"$name.cpio"
    sha256sum "$name.fit" "$name.Image"
    python3 "$s/tools/release/25.12.7/product-vm.py" "$name"
    rm -- "$name.cpio"
done
