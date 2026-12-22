#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Isolated non-product experiment. Never overwrite the release configuration,
# publish the trial ELF/firmware, access a router or use a shared build cache.
set -euo pipefail
s=$(realpath "${1:?checkout}");w=$(realpath -m "${2:?new isolated directory}");mkdir -m700 "$w";cd "$w"
test "$(uname -m)" = aarch64;test "${CI:-}" = true
origin=https://downloads.openwrt.org/releases/25.12.7/targets/mediatek/filogic
image=openwrt-25.12.7-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin
curl -fsSL --retry 3 "$origin/$image" -o stock.bin
echo '1d09340f9311d2b689733c04cb917d8e4934a4ff0dc40f24ed99f4a6e9d30f1a  stock.bin' | sha256sum --strict -c -
tar -xOf stock.bin sysupgrade-xiaomi_mi-router-ax3000t/root > stock.sq
sudo unsquashfs -no-progress -d stock stock.sq >/dev/null
# Reuse only the explicit, public measured PGO input, never objects between arms.
profile="$RUNNER_TEMP/pgo.profdata"
python3 "$s/tools/release/25.12.7/frozen-pgo.py" "$s" "$profile"
for opt in 3 s z;do
    export CARGO_TARGET_DIR="$w/build-$opt"
    unset CARGO_PROFILE_RELEASE_OPT_LEVEL
    if [[ $opt != 3 ]];then export CARGO_PROFILE_RELEASE_OPT_LEVEL=$opt;fi
    bash "$s/tools/release/dnsmasq-pgo.sh" build use "$s" "$w/elf-$opt" "$profile"
    sudo cp -a stock "isolated-$opt"
    sudo install -m755 "$w/elf-$opt/dnsmasq-rs" "isolated-$opt/usr/sbin/dnsmasq"
    stat -c '%s %n' "elf-$opt/dnsmasq-rs"; sha256sum "elf-$opt/dnsmasq-rs"
done
# The normal compiler arm must genuinely be the independently compiled new
# product DNS binary, not a purported equivalent or a historical substitute.
echo '4ce6802ae383075e0ee04f12573e1d63e8206dd327d6deeea6b2784b476c7687  elf-3/dnsmasq-rs' | sha256sum --strict -c -
python3 - <<'PY'
import hashlib,json,pathlib
out={}
for p in sorted(pathlib.Path.cwd().glob('elf-*/dnsmasq-rs')):
    data=p.read_bytes()
    if data[:6]!=b'\x7fELF\x02\x01' or data[18:20]!=b'\xb7\x00':raise ValueError(p)
    out[p.parent.name]={'bytes':len(data),'sha256':hashlib.sha256(data).hexdigest()}
if len(set(d['sha256'] for d in out.values()))!=3:raise ValueError('compile variants did not change')
pathlib.Path('inputs.json').write_text(json.dumps(out,indent=2,sort_keys=True)+'\n')
PY
sudo env HOST_NETWORK_NS="$(readlink /proc/self/ns/net)" unshare --mount --propagation private --net --pid --ipc --fork --mount-proc -- \
    python3 "$s/tools/release/firmware-acceptance/dns-resources.py" "$w/stock" "$w/isolated-3" "$w/measurement" \
      --size-root "$w/isolated-s" --min-size-root "$w/isolated-z"
for f in dns-results.json normal-dns-controls.json;do sudo install -m644 "measurement/$f" "$w/$f";done
