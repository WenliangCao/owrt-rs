#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Diskless, NIC-less virt. The Filogic config logs to ramoops (no PL011 console).
set -euo pipefail
export LC_ALL=C
here=$(cd "$(dirname "$0")" && pwd)
image=$(realpath "${1:?path to an isolated local ARM64 Image}")
kind=${2:?plain|direct|screen|profile}
case $kind in
    plain|direct|screen) [[ $# == 2 ]] ;;
    profile)
        [[ $# == 3 ]]
        elf=$(realpath "$3")
        inc=$(realpath "${QEMU_PLUGIN_INCLUDE:?directory with QEMU v10.0.13 qemu-plugin.h}")
        printf '%s  %s\n' ceca12f3ba448340b38223617b1c66d7b92e0e0d78687d1e108c42287542836e "$inc/qemu-plugin.h" |
            sha256sum --quiet --strict -c -
        kind=screen
        ;;
    *) exit 2 ;;
esac
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
"${CROSS_COMPILE:?Filogic SDK compiler prefix}gcc" -O2 -Wall -Werror -static "$here/init.c" -o init
printf 'init\n' | cpio --quiet --create -H newc --owner=0:0 > root.cpio
q=(qemu-system-aarch64 -cpu cortex-a53 -nographic -no-reboot -nodefaults -nic none -m 256M)
cmdline='rdinit=/init printk.devkmsg=on panic_on_warn=1 panic=1 loglevel=8'
if [[ $kind == screen ]]; then
    q+=(-smp 1 -accel tcg,thread=single -icount shift=0,align=off,sleep=off)
    cmdline+=' fe_softbench=1'
else
    q+=(-smp 2)
fi
"${q[@]}" -machine virt,dumpdtb=virt.dtb
if [[ $# == 3 ]]; then
    read -ra glib <<<"$(pkg-config --cflags glib-2.0)"
    cc -O2 -shared -fPIC -Wall -Wextra -Werror -Wno-unused-parameter \
        -I"$inc" "${glib[@]}" "$here/pcs.c" -o pc.so
    "${CROSS_COMPILE}nm" -Sn --defined-only "$elf" >nm.out
    base=$(awk '$4=="mtk_probe" {print $1}' nm.out)
    [[ $base =~ ^[0-9a-f]{16}$ && $work != *,* ]]
    q+=(-plugin "$work/pc.so,base=$base" -D "$work/pcs.log" -d plugin)
fi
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
rc=0
timeout 240 "${q[@]}" -machine virt,memory-backend=mem \
    -object memory-backend-file,id=mem,size=256M,mem-path=ram,share=on \
    -dtb virt.dtb -kernel "$image" -initrd root.cpio -append "$cmdline" || rc=$?
dd if=ram bs=1M skip=254 count=1 status=none | strings >messages
fail() { tail -100 messages >&2; exit 1; }
[[ $rc == 0 ]] || fail
require() { [[ $(grep -Ec "$1" messages) == 1 ]] || fail; }
require 'FE-GUEST-READY'
require 'reboot: Power down'
if grep -Eq 'WARNING:|BUG:|Oops:|Kernel panic|Unknown symbol|Call trace:|invariant failed|failed line|fail line' messages; then fail; fi
if [[ $kind == plain ]]; then
    if grep -Eq 'fe-(direct|payload|qdma|qdma-liveness|softbench|xdp-direct):' messages; then fail; fi
else
    require 'fe-direct: pass=[1-9][0-9]* fail=0 digest=[a-f0-9]{8}'
    require 'fe-payload: streaming-txrx=0 pool-xdp=0 digest=[a-f0-9]{8}'
    require 'fe-qdma-liveness: stop-kick=[01] completed=[05] queued=5'
    require 'fe-qdma-liveness: xdp-budget=2 first-return=[02] still-complete=1 next-return=[01]'
    require 'fe-qdma: result=0 digest=[a-f0-9]{8}'
    require 'fe-xdp-direct: status=0 pass=2 drop=3 .* digest=[a-f0-9]{8}'
fi
if [[ $kind == screen ]]; then
    for length in 64 1500; do
        require "fe-softbench: bytes_per_frame=$length .* rx_frames=4096 tx_frames=4096 .* digest=[a-f0-9]{8}"
    done
    require 'fe-softbench: status=0'
fi
grep -E 'fe-(direct|payload|qdma|qdma-liveness|softbench|xdp-direct):|FE-GUEST-READY|reboot: Power down' messages
if [[ $# == 3 ]]; then
    python3 -B "$here/pcs.py" nm.out pcs.log
fi
