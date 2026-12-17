#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Boot the actual OpenWrt Image and stripped package modules. No virtual radio.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
observer=$(realpath "$here/../../../../../tools/wed-bench")
identities=${WED_IDENTITIES:-}
if [[ -n $identities ]]; then identities=$(realpath -m "$identities"); fi
trees=("$(realpath "$1")" "$(realpath "$2")" "$(realpath "$3")")
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
WED_IMAGES="$out/images" "$here/products.sh" "$@"
if [[ -n ${WED_RELEASE:-} ]]; then
    python3 "$here/image.py" "${trees[0]}" "$out/images/release" release "$WED_RELEASE"
    for fw in wo wm wa rom_patch; do
        cmp "$out"/images/{c,release}/fs/lib/firmware/mediatek/mt7981_"$fw".bin
    done
fi
cd "$out"
sed 's|dt=/sys/firmware/devicetree/base|dt=/board|' "$observer/read.sh" >read.sh
cc -DWED_PRODUCT -Wall -Werror -O2 -static "$here/init.c" -o init
qemu=(qemu-system-aarch64 -cpu cortex-a53 -smp 2 -m 256M -nographic -no-reboot -nodefaults -nic none)
# Preserve the product config. Collect the console in the last 2 MiB of virt RAM.
"${qemu[@]}" -machine virt,dumpdtb=virt.dtb
node=/reserved-memory/ramoops@4fe00000
fdtput -cp virt.dtb "$node"
fdtput -t i virt.dtb /reserved-memory '#address-cells' 2
fdtput -t i virt.dtb /reserved-memory '#size-cells' 2
fdtput virt.dtb /reserved-memory ranges
fdtput -t s virt.dtb "$node" compatible ramoops
fdtput -tx virt.dtb "$node" reg 0 4fe00000 0 100000
fdtput -tx virt.dtb "$node" console-size 80000
fdtput -tx virt.dtb "$node" record-size 80000
module() {
    echo "file /$3 images/$1/fs/lib/modules/6.12.112/$2.ko 0600 0 0" >>list
}
run_pair() {
    local mode=$1 other=$2 k=$3 suffix='' ops tx name fs=images/$1/fs
    if [[ $other == rust ]]; then suffix=_wed_rs_v2_1536_12288_0; fi
    if [[ $other == compact ]]; then suffix=_wed_rs_v2_512_4096_1; fi
    ops=mtk_soc_wed_ops$suffix tx=mt76_tx$suffix
    cat >list <<END
dir /dev 0755 0 0
dir /proc 0755 0 0
dir /sys 0755 0 0
dir /bin 0755 0 0
file /bin/busybox $fs/bin/busybox 0755 0 0
file /read.sh read.sh 0400 0 0
file /request request 0400 0 0
nod /dev/null 0666 0 0 c 1 3
nod /dev/kmsg 0600 0 0 c 1 11
file /init init 0755 0 0
file /nft $fs/usr/sbin/nft 0755 0 0
dir /lib 0755 0 0
dir /lib/modules 0755 0 0
dir /lib/modules/6.12.112 0755 0 0
END
    # virt needs its own DT. Supply only three raw properties as test inputs
    # under a private path, never replacing the guest hardware description.
    for name in /board /board/chosen /board/soc /board/soc/fixture /board/soc/fixture/mdio-bus /board/soc/fixture/mdio-bus/switch@1f; do
        echo "dir $name 0755 0 0" >>list
    done
    for name in model chosen/bootargs-append soc/fixture/mdio-bus/switch@1f/status; do
        echo "file /board/$name images/$mode/board/${name##*/} 0444 0 0" >>list
    done
    echo 'dir /lib/firmware 0755 0 0' >>list
    echo 'dir /lib/firmware/mediatek 0755 0 0' >>list
    for name in wo wm wa rom_patch; do
        echo "file /lib/firmware/mediatek/mt7981_$name.bin $fs/lib/firmware/mediatek/mt7981_$name.bin 0444 0 0" >>list
    done
    echo metadata >request
    for name in awk cat dmesg sha256sum uname; do
        echo "slink /bin/$name busybox 0777 0 0" >>list
    done
    for name in mt76 mt76-connac-lib mt7915e; do
        echo "slink /lib/modules/6.12.112/$name.ko /${name//-/_} 0777 0 0" >>list
    done
    for name in lib/ld-musl-aarch64.so.1 lib/libgcc_s.so.1 usr/lib/lib{nftables.so.1,nftnl.so.11,mnl.so.0,jansson.so.4}; do
        echo "file /lib/${name##*/} $fs/$name 0755 0 0" >>list
    done
    for name in libcrc32c nfnetlink nf_defrag_ipv4 nf_defrag_ipv6 nf_conntrack nf_nat \
        nf_tables nf_flow_table nf_flow_table_inet nft_flow_offload \
        compat cfg80211 mac80211 mt76 mt76-connac-lib mt7915e; do
        module "$mode" "$name" "${name//-/_}"
    done
    if [[ $mode == release ]]; then
        # Keep the original release isolated from rebuilt modules and the test driver.
        echo 'file /release request 0400 0 0' >>list
    else
        echo "file /wed_tc tc-$mode/wed_tc.ko 0600 0 0" >>list
        module "$other" mt76 other_core
        module "$other" mt76-connac-lib other_connac
        module "$other" mt7915e other_frontend
    fi
    "$k/usr/gen_init_cpio" list >root.cpio
    : >ram
    truncate -s 256M ram
    timeout 120 "${qemu[@]}" -machine virt,memory-backend=mem \
        -object memory-backend-file,id=mem,size=256M,mem-path=ram,share=on \
        -dtb virt.dtb -kernel "images/$mode/Image" -initrd root.cpio \
        -append 'rdinit=/init printk.devkmsg=on panic_on_warn=1 panic=1 loglevel=8'
    dd if=ram bs=1M skip=254 count=1 status=none | strings >messages
    echo "kernel=$mode foreign_manifest=$other"
    if [[ $(grep -Fc WED-MODULES-PASS messages) != 1 ]] || ! grep -F 'reboot: Power down' messages ||
        grep -E 'WARNING:|BUG:|Oops:|Kernel panic' messages ||
        sed '/WED-ABI-BEGIN/,/WED-ABI-END/d' messages | grep -F 'Unknown symbol'; then
        tail -60 messages >&2
        exit 1
    fi
    grep -F WED-MODULES-PASS messages
    python3 -B "$here/check-identity.py" "images/$mode/identity.json" "images/$other/identity.json" messages || { tail -90 messages >&2; exit 1; }
    [[ $(grep -Fc WED-FLOWTABLE-PASS messages) == 3 ]]
    if [[ $mode != release ]]; then
        grep -F "Unknown symbol $ops (err -2)" messages
        grep -F "Unknown symbol $tx (err -2)" messages
        [[ $(grep -Fc WED-TC-PASS messages) == 3 ]]
        [[ $(grep -Fc WED-NETNS-PASS messages) == 3 ]]
    fi
    grep -E 'WED-(module-bytes|FLOWTABLE-PASS|TC-PASS|NETNS-PASS)' messages
}
# Exercise every directed cross-profile pairing, including the two Rust builds.
modes=(c rust compact)
for i in "${!modes[@]}"; do
    mode=${modes[i]}
    tree=${trees[i]}
    mkdir "tc-$mode"
    "$here/tc.sh" "$tree" "$out/tc-$mode"
    linux=$(realpath "$tree"/build_dir/target-*/linux-mediatek_filogic/linux-6.12.112)
    for other in "${modes[@]}"; do
        if [[ $mode != "$other" ]]; then run_pair "$mode" "$other" "$linux"; fi
    done
done
if [[ -n ${WED_RELEASE:-} ]]; then
    linux=$(realpath "${trees[0]}"/build_dir/target-*/linux-mediatek_filogic/linux-6.12.112)
    run_pair release c "$linux"
    modes+=(release)
fi
if [[ -n $identities ]]; then
    mkdir -m 700 "$identities"
    for mode in "${modes[@]}"; do cp "images/$mode/identity.json" "$identities/$mode.json"; done
fi
echo WED-IMAGE-BOOT-PASS
