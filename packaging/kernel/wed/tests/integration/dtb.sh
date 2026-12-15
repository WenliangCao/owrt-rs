#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Check the AX3000T board description separately from QEMU's virt DTB.
set -euo pipefail
cd "${1:?prepared directory}"
for src in linux candidate; do
    cpp -nostdinc -I "$src/include" -I "$src/arch/arm64/boot/dts/mediatek" \
        -I "$src/arch/arm64/boot/dts" -undef -D__DTS__ -x assembler-with-cpp \
        owrt/target/linux/mediatek/dts/mt7981b-xiaomi-mi-router-ax3000t.dts > "$src.dts"
    dtc -q -I dts -O dtb -o "$src.dtb" "$src.dts"
done
cmp linux.dtb candidate.dtb
sha256sum linux.dtb candidate.dtb
read_hex() { fdtget -tx candidate.dtb "$@"; }
wed=/soc/wed@15010000
eth=/soc/ethernet@15100000
wifi=/soc/$(fdtget -l candidate.dtb /soc | grep '@18000000$')
[[ $(fdtget candidate.dtb / model) == 'Xiaomi Mi Router AX3000T' ]]
[[ $(fdtget candidate.dtb "$wifi" status) == okay ]]
[[ $(read_hex "$wifi" reg) == '0 18000000 0 1000000 '* ]]
[[ $(read_hex "$eth" mediatek,wed) == "$(read_hex "$wed" phandle)" ]]
[[ $(read_hex "$wed" reg) == '0 15010000 0 1000' ]]
for pair in wo-ccif:151a5000 wo-ilm:151e0000 wo-dlm:151e8000 wo-cpuboot:15194000; do
    [[ $(read_hex "$wed" "mediatek,${pair%:*}") == "$(read_hex "/soc/syscon@${pair#*:}" phandle)" ]]
done
[[ $(read_hex /soc/syscon@151e8000 reg) == '0 151e8000 0 2000' ]]
[[ $(read_hex /soc/syscon@151e0000 reg) == '0 151e0000 0 8000' ]]
emi=/reserved-memory/wo-emi@47d80000
data=/reserved-memory/wo-data@47dc0000
[[ $(fdtget candidate.dtb "$wed" memory-region-names) == 'wo-emi wo-data' ]]
[[ $(read_hex "$wed" memory-region) == "$(read_hex "$emi" phandle) $(read_hex "$data" phandle)" ]]
[[ $(read_hex "$emi" reg) == '0 47d80000 0 40000' ]]
[[ $(read_hex "$data" reg) == '0 47dc0000 0 240000' ]]
echo WED-DTB-PASS
