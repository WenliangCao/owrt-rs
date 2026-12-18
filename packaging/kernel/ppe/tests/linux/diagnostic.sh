#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Isolated diagnostic kernel and Rust sysroot, never an Image for deployment.
set -euo pipefail
unset PPE_SCREEN
export LC_ALL=C ARCH=arm64
export KBUILD_BUILD_TIMESTAMP='Sun Dec 06 00:00:00 UTC 2026' KBUILD_BUILD_USER=ci
export KBUILD_BUILD_HOST=owrt KBUILD_BUILD_VERSION=1
here=$(cd "$(dirname "$0")" && pwd)
kernel=$(realpath "${1:?linux-6.12.112.tar.xz}")
archive=$(realpath "${2:?OpenWrt 981c978e tar.gz}")
rustsrc=$(realpath "${3:?rust-src-1.100.1.tar.xz}")
sh "$here/../../../../../tools/toolchain_identity.sh"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
"$here/unpack.sh" "$kernel" "$archive"
linux=$work/linux-6.12.112
cd "$linux"
make ARCH=arm64 tinyconfig
scripts/config -e EXPERT -e NET -e PAGE_POOL -e TTY -e PRINTK -e BUG -e SERIAL_AMBA_PL011 \
    -e SERIAL_AMBA_PL011_CONSOLE -e BINFMT_ELF -e BLK_DEV_INITRD -e PROC_FS \
    -e SYSFS -e DEBUG_FS -e DEBUG_FS_ALLOW_ALL -e DEBUG_KERNEL -e PROVE_LOCKING \
    -e DEBUG_ATOMIC_SLEEP -e KALLSYMS -e MODULES -e MODULE_UNLOAD -e MFD_SYSCON \
    -e DMA_API_DEBUG -e DMA_API_DEBUG_SG -e DEBUG_VM -e DEBUG_PAGEALLOC \
    -e DEBUG_PAGEALLOC_ENABLE_DEFAULT -e FUTEX -e MULTIUSER -e POSIX_TIMERS \
    -e NETDEVICES -e INET -e IPV6 -e NET_SCHED -e NET_CLS_FLOWER -e NET_CLS_ACT \
    -e NETFILTER -e NETFILTER_ADVANCED -e NETFILTER_INGRESS -e NF_CONNTRACK -e NF_FLOW_TABLE \
    -e ARCH_MEDIATEK -e ETHERNET -e NET_VENDOR_MEDIATEK -e NET_MEDIATEK_SOC \
    -e BRIDGE -e NET_DSA -e VLAN_8021Q -e PHYLIB -e OF -e SMP \
    -e KASAN -e KASAN_GENERIC -e KASAN_OUTLINE -e KASAN_VMALLOC -e KASAN_STACK \
    -e UBSAN -e UBSAN_BOUNDS -d SLUB_TINY --set-val NR_CPUS 4 -d WERROR
make ARCH=arm64 olddefconfig
for flag in BUG PAGE_POOL PROVE_LOCKING PROVE_RCU LOCKDEP DEBUG_ATOMIC_SLEEP DMA_API_DEBUG DMA_API_DEBUG_SG \
        DEBUG_VM DEBUG_PAGEALLOC DEBUG_PAGEALLOC_ENABLE_DEFAULT MODULES MODULE_UNLOAD \
        NET_MEDIATEK_SOC NET_MEDIATEK_SOC_WED NET_DSA NF_CONNTRACK NF_FLOW_TABLE \
        NET_CLS_FLOWER NET_CLS_ACT KASAN_GENERIC KASAN_VMALLOC KASAN_OUTLINE KASAN_STACK UBSAN_BOUNDS; do
    grep -qx "CONFIG_${flag}=y" .config || { echo "Missing $flag" >&2; exit 1; }
done
sha256sum .config
make -j"${JOBS:-3}" Image modules
PPE_LINUX="$linux" "$here/run.sh" "$linux" "$rustsrc"
echo PPE-DIAGNOSTIC-PASS
