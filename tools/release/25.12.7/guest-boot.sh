#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Isolated reproducible compatibility smoke test. No NIC, writable disk,
# monitor, host filesystem or hardware passed into the guest.
set -euo pipefail
s=$(realpath "${1:?repository}"); t=$(realpath "${2:?qualification directory}"); new=$(realpath "${3:?candidate root}")
out=$t/boot; mkdir "$out"
sha=10380bc7e628ab16c5a946894b42739d8ed00eebdb41b963776e14e689ece711
curl -fLsS --retry 3 https://downloads.openwrt.org/releases/25.12.7/targets/armsr/armv8/openwrt-25.12.7-armsr-armv8-generic-kernel.bin -o "$out/Image"
echo "$sha  $out/Image" | sha256sum -c -
mkdir -p "$out/observer/etc/rc.d"
install -m755 "$s/tools/release/25.12.7/guest-rc.sh" "$out/observer/etc/rc.d/S99zz-qualify"
roots=("$t/stock" "$t/old" "$new"); labels=(stock-25.12.7 owrt-rs-v0.6.0 candidate)
for idx in 0 1 2; do
    root=${roots[$idx]}; name=${labels[$idx]}
    [[ ! -e $root/etc/rc.d/S99zz-qualify && -x $root/sbin/init && -x $root/sbin/procd ]]
    # OpenWrt's generic kernel config has CONFIG_RD_GZIP unset. Use plain
    # newc instead of depending on optional initrd decompression.
    # Do NOT modify the extracted roots. Two concatenated newc archives: the
    # installed tree including hard links/console, then a late-stage observer.
    for dir in "$root" "$out/observer"; do
        (cd "$dir"; sudo find . -xdev -print0 | LC_ALL=C sort -z | sudo cpio --null --quiet -o -H newc --owner=0:0)
    done >"$out/$name.cpio"
    (cd "$out"; python3 "$s/tools/release/25.12.7/guest-monitor.py" "$name")
    rm -- "$out/$name.cpio"
done
