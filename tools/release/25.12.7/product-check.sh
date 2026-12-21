#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Run only on an ephemeral ARM CI host after native assembly.
set -euo pipefail
s=$(realpath "${1:?repository}"); t=$(realpath "${2:?source buildroot}"); new=$(realpath -m "${3:?unpacked candidate}"); w=$(realpath -m "${4:?new work}")
mkdir -m 700 "$w"; cd "$w"
b=sysupgrade-xiaomi_mi-router-ax3000t
unpack=${UNSQUASHFS:-$t/staging_dir/host/bin/unsquashfs4}
fetch() { curl -fLsS --retry 3 "$2" -o "$1.bin"; echo "$3  $1.bin" | sha256sum -c -; tar -xOf "$1.bin" "$b/root" >"$1.sq"; sudo "$unpack" -no-progress -d "$1" "$1.sq" >/dev/null; }
fetch stock https://downloads.openwrt.org/releases/25.12.7/targets/mediatek/filogic/openwrt-25.12.7-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin 1d09340f9311d2b689733c04cb917d8e4934a4ff0dc40f24ed99f4a6e9d30f1a
fetch old https://github.com/WenliangCao/owrt-rs/releases/download/v0.6.0/owrt-0.6.0-openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin 3cfca10ee024f20bf0df16afa7722fe8f3f0ff33a25bdf97e79985e64d47b99c
kind='final firmware candidate'
if [[ -n ${BOUNDARY_PROGRAMS:-} ]]; then
    # Fast CI for two binaries only. Keep the fixture labelled as such:
    # this root is not the final compiled and integrated system.
    [[ ! -e $new && -d $BOUNDARY_PROGRAMS ]]
    sudo cp -a stock "$new"
    for name in uci ubusd; do
        sudo install -m755 "$BOUNDARY_PROGRAMS/$name" "$new/sbin/$name"
    done
    kind='isolated .7 stock root with only candidate uci/ubusd'
fi
sudo env CANDIDATE_KIND="$kind" HOST_NETWORK_NS="$(readlink /proc/self/ns/net)" unshare --mount --propagation private --net --pid --ipc --fork --mount-proc -- \
  python3 "$s/tools/release/25.12.7/product-check.py" stock old "$new" report
sudo chown "$(id -u):$(id -g)" report/result.json
