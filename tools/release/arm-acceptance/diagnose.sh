#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
s=$(cd "$(dirname "$0")/../../.." && pwd -P); w=$1; cd "$w"
n=owrt-rs-v0.6.0; b=sysupgrade-xiaomi_mi-router-ax3000t
curl -fsSL --retry 3 https://github.com/WenliangCao/owrt-rs/releases/download/v0.6.0/owrt-0.6.0-openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin -o old.bin
echo '3cfca10ee024f20bf0df16afa7722fe8f3f0ff33a25bdf97e79985e64d47b99c  old.bin' | sha256sum --strict -c -
tar -xOf old.bin "$b/kernel" >"$n.fit"; tar -xOf old.bin "$b/root" >root.sq
sudo unsquashfs -no-progress -d original root.sq >/dev/null
dumpimage -T flat_dt -p 0 -o kernel.lzma "$n.fit" >/dev/null
xz --format=lzma -dc kernel.lzma >"$n.Image"
mkdir -p observer/etc/rc.d
musl-gcc -static -Os -Wall -Wextra -Werror "$s/tools/release/arm-acceptance/observer.c" -o observer/qa-early-init
sudo mknod -m600 observer/qa-kmsg c 1 11
awk 'NR==1 {print;print "echo entered > /tmp/qa-s99.entered";next} {gsub(">/dev/console",">/qa-kmsg"); print}' \
  "$s/tools/release/25.12.7/guest-rc.sh" >observer/etc/rc.d/S99zz-qualify
chmod +x observer/etc/rc.d/S99zz-qualify
for dir in original observer; do
  (cd "$dir"; sudo find . -xdev -print0 | LC_ALL=C sort -z | sudo cpio --null --quiet -o -H newc --owner=0:0)
done >"$n.cpio"
sed 's@rdinit=/sbin/init @rdinit=/qa-early-init @' "$s/tools/release/25.12.7/product-vm.py" >diagnostic-vm.py
set +e; python3 diagnostic-vm.py "$n"; rc=$?; set -e
grep -E 'OWRT-(REF|QUAL)|system|network|ubus list' "$n-matched.log" | tail -110
# This is an observation task; keep the distinction explicit in its actual
# job verdict. No success if our diagnostic never observed the late gate.
exit "$rc"
