#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Offline ARM64 suite. Use only disposable sources and a virt guest kernel.
set -euo pipefail
export LC_ALL=C
pair=$(realpath "${1:?directory from integration/prepare.sh}")
guest=$(realpath "${2:?kernel from qemu/kernel.sh}")
cd "$(dirname "$0")"
[[ $(uname -m) == aarch64 ]]
cargo -V | grep -F huacnlee/cargo
linux=$pair/linux
mt=$pair/mt76
./integration/borrow.sh
./integration/overlay.sh "$pair"
./integration/dtb.sh "$pair"
./integration/kbuild.sh "$guest"
./hw/run.sh "$linux"
./dma/run.sh "$linux"
python3 reset/run.py "$linux"
./debug/run.sh "$linux"
../wo/tests/run.sh "$linux"
./mt76/run.sh "$linux" "$mt"
# Install into a minimal scratch tree. Do not depend on an earlier build's
# selected profile or modify a source tree being used by another build.
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
eth=drivers/net/ethernet/mediatek
mkdir -p "$out/$eth"
awk '{print $2}' ../linux.sha256 | tar -C "$linux" -cf - -T - | tar -C "$out" -xf -
cp "$linux/$eth/"*.h "$out/$eth/"
for mode in default compact; do
    options=()
    if [[ $mode == compact ]]; then options=(--ring 512 --npkt 4096); fi
    python3 ../install.py --linux "$out" "${options[@]}"
    ./lifecycle/run.sh "$guest" "$out" "$mt"
done
./hw/qemu/run.sh "$guest"
./dma/qemu/run.sh "$guest"
./debug/qemu/run.sh "$guest"
../wo/tests/qemu/run.sh "$guest"
./reset/qemu/run.sh "$guest" "$mt"
./mt76/qemu/run.sh "$guest" "$mt"
echo WED-CHECK-PASS
