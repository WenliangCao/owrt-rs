#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Boot the actual OpenWrt Image and stripped package modules. No virtual radio.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
"$here/products.sh" "$@"
stock=$(realpath "$1")
rust=$(realpath "$2")
compact=$(realpath "$3")
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
cd "$out"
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
    local files=("$1"/build_dir/target-*/linux-mediatek_filogic/"$2"*/ipkg-*/kmod-*/lib/modules/6.12.112/"$3.ko")
    [[ ${#files[@]} == 1 && -f ${files[0]} ]]
    echo "file /$4 ${files[0]} 0600 0 0" >>list
}
# Only run nft inside the network-isolated guest. Bundle the host tool and
# its dynamic libraries next to the test PID 1, outside the product tree.
nft=$(command -v nft)
{
    echo "file /nft $nft 0755 0 0"
    echo 'dir /lib 0755 0 0'
    ldd "$nft" | awk '
        $2 == "=>" && $3 ~ /^\// {print "file /lib/" $1, $3, "0755 0 0"}
        $1 ~ /^\/lib\/ld-/ {print "file", $1, $1, "0755 0 0"}'
} >nft.list
run_pair() {
    local tree=$1 other=$2 k suffix ops tx name
    k=$(realpath "$tree"/build_dir/target-*/linux-mediatek_filogic/linux-6.12.112)
    suffix=
    if [[ $other == "$rust" ]]; then suffix=_wed_rs_v2_1536_12288_0; fi
    if [[ $other == "$compact" ]]; then suffix=_wed_rs_v2_512_4096_1; fi
    ops=mtk_soc_wed_ops$suffix tx=mt76_tx$suffix
    cat >list <<END
dir /dev 0755 0 0
dir /proc 0755 0 0
nod /dev/kmsg 0600 0 0 c 1 11
file /init init 0755 0 0
file /wed_tc tc-${tree##*/}/wed_tc.ko 0600 0 0
END
    cat nft.list >>list
    for name in libcrc32c nfnetlink nf_defrag_ipv4 nf_defrag_ipv6 nf_conntrack nf_nat \
        nf_tables nf_flow_table nf_flow_table_inet nft_flow_offload; do
        module "$tree" packages "$name" "$name"
    done
    for name in compat cfg80211 mac80211; do
        module "$tree" mac80211-regular/backports- "$name" "$name"
    done
    for name in mt76 mt76-connac-lib mt7915e; do
        module "$tree" mt76- "$name" "${name//-/_}"
    done
    module "$other" mt76- mt76 other_core
    module "$other" mt76- mt76-connac-lib other_connac
    module "$other" mt76- mt7915e other_frontend
    "$k/usr/gen_init_cpio" list >root.cpio
    : >ram
    truncate -s 256M ram
    timeout 120 "${qemu[@]}" -machine virt,memory-backend=mem \
        -object memory-backend-file,id=mem,size=256M,mem-path=ram,share=on \
        -dtb virt.dtb -kernel "$k/arch/arm64/boot/Image" -initrd root.cpio \
        -append 'rdinit=/init printk.devkmsg=on panic_on_warn=1 panic=1 loglevel=8'
    dd if=ram bs=1M skip=254 count=1 status=none | strings >messages
    echo "kernel=$tree rejected=$other"
    if ! grep -F 'WED-MODULES-PASS' messages || ! grep -F 'reboot: Power down' messages ||
        ! grep -F "Unknown symbol $ops (err -2)" messages || ! grep -F "Unknown symbol $tx (err -2)" messages ||
        grep -E 'WARNING:|BUG:|Oops:|Kernel panic' messages ||
        sed '/WED-ABI-BEGIN/,/WED-ABI-END/d' messages | grep -F 'Unknown symbol'; then
        tail -60 messages >&2
        exit 1
    fi
    [[ $(grep -Fc WED-FLOWTABLE-PASS messages) == 3 ]]
    [[ $(grep -Fc WED-TC-PASS messages) == 3 ]]
    [[ $(grep -Fc WED-NETNS-PASS messages) == 3 ]]
    grep -E 'WED-(module-bytes|FLOWTABLE-PASS|TC-PASS|NETNS-PASS)' messages
}
# Exercise every directed cross-profile pairing, including the two Rust builds.
for tree in "$stock" "$rust" "$compact"; do
    mkdir "tc-${tree##*/}"
    "$here/tc.sh" "$tree" "$out/tc-${tree##*/}"
    for other in "$stock" "$rust" "$compact"; do
        if [[ $tree != "$other" ]]; then run_pair "$tree" "$other"; fi
    done
done
