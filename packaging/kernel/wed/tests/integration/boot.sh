#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
here=$(realpath "$(dirname "$0")")
cd "${1:?prepared directory}"
cc -O2 -Wall -Werror -static "$here/init.c" -o init
for mode in ${2:-c rust}; do
    case "$mode" in
        c) bp=backports mt=mt76 other=radio
            suffix=$(sed -n 's/^#define MTK_WED_ABI(name) name##//p' candidate/include/linux/soc/mediatek/wed_profile.h)
            [[ $suffix =~ ^_wed_rs_v2_[0-9]+_[0-9]+_[01]$ ]]
            ops=mtk_soc_wed_ops$suffix tx=mt76_tx$suffix ;;
        rust) bp=wireless mt=radio other=mt76 ops=mtk_soc_wed_ops tx=mt76_tx ;;
        *) exit 2 ;;
    esac
    cat > "$mode/contents" <<CONTENTS
dir /proc 0755 0 0
dir /dev 0755 0 0
nod /dev/console 0600 0 0 c 5 1
file /init init 0755 0 0
file /compat $bp/compat/compat.ko 0600 0 0
file /cfg80211 $bp/net/wireless/cfg80211.ko 0600 0 0
file /mac80211 $bp/net/mac80211/mac80211.ko 0600 0 0
file /mt76 $mt/mt76.ko 0600 0 0
file /mt76_connac_lib $mt/mt76-connac-lib.ko 0600 0 0
file /mt7915e $mt/mt7915/mt7915e.ko 0600 0 0
file /other_core $other/mt76.ko 0600 0 0
file /other_connac $other/mt76-connac-lib.ko 0600 0 0
file /other_frontend $other/mt7915/mt7915e.ko 0600 0 0
CONTENTS
    "$mode/usr/gen_init_cpio" "$mode/contents" > "$mode/root.cpio"
    timeout 120 qemu-system-aarch64 -machine virt -cpu cortex-a53 -smp 2 -m 512M \
        -nographic -no-reboot -nodefaults -serial stdio -nic none \
        -kernel "$mode/arch/arm64/boot/Image" -initrd "$mode/root.cpio" \
        -append 'console=ttyAMA0 rdinit=/init panic_on_warn=1 panic=-1' > "$mode/console" 2>&1
    tr -d '\r' < "$mode/console" > "$mode/boot.log"
    grep -F "Unknown symbol $ops (err -2)" "$mode/boot.log"
    grep -F "Unknown symbol $tx (err -2)" "$mode/boot.log"
    sed '/^WED-ABI-BEGIN$/,/^WED-ABI-END$/d' "$mode/boot.log" > "$mode/normal.log"
    if ! grep -Fx WED-MODULES-PASS "$mode/normal.log" ||
            grep -E 'WARNING:|BUG:|Oops:|Kernel panic' "$mode/boot.log" ||
            grep -F 'Unknown symbol' "$mode/normal.log"; then
        tail -50 "$mode/boot.log" >&2
        exit 1
    fi
    grep -F WED-module-bytes "$mode/normal.log"
done
