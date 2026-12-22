#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Run only in diskless, NIC-less QEMU. Never load a module into the host.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
image=$(realpath "${2:-${PPE_IMAGE:?path to the pinned AX3000T sysupgrade file}}")
module=$(realpath "${1:?path to PPE test .ko}")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
if [[ -n ${2:-} ]]; then
    # Only for isolated, freshly linked local kernels.
    cp "$image" Image
else
case $(sha256sum "$image" | cut -d' ' -f1) in
    286dbbaf16588c22daeaf6dbc8ca02573a1c30fbeb8592e3ba58b865c8726043) echo OpenWrt-25.12.6 ;;
    1d09340f9311d2b689733c04cb917d8e4934a4ff0dc40f24ed99f4a6e9d30f1a) echo OpenWrt-25.12.7 ;;
    e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38) echo owrt-rs-v0.4.1 ;;
    *) echo "wrong image" >&2; exit 1 ;;
esac
tar -xOf "$image" sysupgrade-xiaomi_mi-router-ax3000t/kernel > fit
[[ $(fdtget fit /images/kernel-1 compression) == lzma ]]
fdtget -t bx fit /images/kernel-1 data | python3 -c '
import sys
carry = b""
while chunk := sys.stdin.buffer.read(65536):
    data, carry = (carry + chunk).rsplit(b" ", 1)
    sys.stdout.buffer.write(bytes(int(x, 16) for x in data.split()))
sys.stdout.buffer.write(bytes(int(x, 16) for x in carry.split()))
' | xz --format=lzma -dc > Image
fi
sha256sum Image "$module"
cp "$module" ppe_lab.ko
"${CROSS_COMPILE:?Filogic SDK compiler prefix}gcc" -O2 -Wall -Werror -static "$here/init.c" -o init
printf 'init\nppe_lab.ko\n' | cpio --quiet --create -H newc --owner=0:0 > root.cpio
q=(qemu-system-aarch64 -cpu cortex-a53 -nographic -no-reboot -nodefaults -nic none)
if [[ ${PPE_SCREEN:-0} == 1 ]]; then
    [[ -z ${2:-} ]] || exit 1
    marker=PPE-LAB-SCREEN-PASS
    q+=(-smp 1 -accel tcg,thread=single -icount shift=0,align=off,sleep=off)
elif [[ ${PPE_RELEASE7_NORMAL:-0} == 1 ]]; then
    marker=PPE-LAB-RELEASE7-PASS
    q+=(-smp 2)
else
    marker=PPE-LAB-PASS
    q+=(-smp 2)
fi
if [[ ${3:-} == diagnostic ]]; then
    # The diagnostic kernel has a real PL011 console and a larger shadow.
    timeout 420 "${q[@]}" -m 768M -machine virt -serial stdio -kernel Image -initrd root.cpio \
        -append 'console=ttyAMA0 rdinit=/init printk.devkmsg=on panic_on_warn=1 panic=1 loglevel=8 kasan.fault=panic' \
        >messages 2>&1 || { tail -100 messages >&2; exit 1; }
    grep -F 'kasan: KernelAddressSanitizer initialized (generic)' messages
    grep -F 'RCU lockdep checking is enabled.' messages
    grep -F 'Lock dependency validator:' messages
    grep -F 'DMA-API: debugging enabled by kernel config' messages
    if grep -E 'KASAN:|UBSAN:|BUG:|WARNING:|possible (circular|recursive)|turning off the locking|debug_locks_off|DMA-API:.*(error|disabled)' messages; then
        grep -E 'suspicious rcu_dereference|rhashtable_lookup|original_tc|owrt_ppe_command' messages >&2 || :
        tail -100 messages >&2
        exit 1
    fi
else
q+=(-m 256M)
"${q[@]}" -machine virt,dumpdtb=virt.dtb
# Filogic kernels lack a PL011 console; retain logs in virt RAM instead.
node=/reserved-memory/ramoops@4fe00000
fdtput -cp virt.dtb "$node"
fdtput -t i virt.dtb /reserved-memory '#address-cells' 2
fdtput -t i virt.dtb /reserved-memory '#size-cells' 2
fdtput virt.dtb /reserved-memory ranges
fdtput -t s virt.dtb "$node" compatible ramoops
fdtput -tx virt.dtb "$node" reg 0 4fe00000 0 100000
fdtput -tx virt.dtb "$node" console-size 80000
fdtput -tx virt.dtb "$node" record-size 80000
truncate -s 256M ram
timeout 180 "${q[@]}" -machine virt,memory-backend=mem \
    -object memory-backend-file,id=mem,size=256M,mem-path=ram,share=on \
    -dtb virt.dtb -kernel Image -initrd root.cpio \
    -append 'rdinit=/init printk.devkmsg=on panic_on_warn=1 panic=1 loglevel=8'
dd if=ram bs=1M skip=254 count=1 status=none | strings >messages
fi
if [[ $(grep -Fc "$marker" messages) != 1 ]] || ! grep -Fq PPE-LAB-UNLOADED messages ||
    ! grep -Fq 'reboot: Power down' messages ||
    grep -Eq 'WARNING:|BUG:|Oops:|Kernel panic|Unknown symbol|PPE-LAB FAIL' messages; then
    tail -100 messages >&2
    exit 1
fi
if [[ $marker == PPE-LAB-PASS ]]; then
    [[ $(grep -Fc 'PPE-LAB nf-bidirectional=40 nf-foe=80 nf-rejected=26' messages) == 1 ]] || exit 1
fi
if [[ -n ${3:-} && $3 != diagnostic ]]; then
    grep -E "PPE-DIRECT $3 rc=0 reads=[0-9]+ binds=[0-9]+ polls=[0-9]+$" messages || { grep -F PPE-DIRECT messages || :; exit 1; }
    # A retried bind or a late counter read is only correct after a timeout.
    if ! grep -Eq "PPE-DIRECT $3 rc=0 reads=[0-9]+ binds=1 polls=1$" messages; then
        grep -Fq 'MIB table busy' messages || { echo "retry without a MIB timeout" >&2; exit 1; }
    fi
fi
grep -E 'PPE-LAB|reboot: Power down' messages
