#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Build in a new private copy, preserving the source tree and product .config.
set -eu
linux=$(realpath "${1:?OpenWrt-patched Linux 6.12.112}")
guest=$(realpath -m "${2:?new ARM64 guest kernel directory}")
case "$guest/" in "$linux/"*) echo 'Guest directory must be outside Linux source' >&2; exit 1 ;; esac
mkdir -m 700 -- "$guest"
cp -a --reflink=auto "$linux/." "$guest/"
chmod 700 -- "$guest"
cd "$guest"
make ARCH=arm64 tinyconfig
scripts/config -e EXPERT -e NET -e PAGE_POOL -e TTY -e PRINTK -e BUG -e SERIAL_AMBA_PL011 \
    -e SERIAL_AMBA_PL011_CONSOLE -e BINFMT_ELF -e BLK_DEV_INITRD -e PROC_FS \
    -e SYSFS -e DEBUG_FS -e DEBUG_FS_ALLOW_ALL -e DEBUG_KERNEL -e PROVE_LOCKING \
    -e DEBUG_ATOMIC_SLEEP -e KALLSYMS -e MODULES -e MODULE_UNLOAD -e MFD_SYSCON \
    -e DMA_API_DEBUG -e DMA_API_DEBUG_SG -e DEBUG_VM -e DEBUG_PAGEALLOC \
    -e DEBUG_PAGEALLOC_ENABLE_DEFAULT -e FUTEX -e MULTIUSER -e POSIX_TIMERS \
    -e FAULT_INJECTION -e FAIL_PAGE_ALLOC -e FAULT_INJECTION_DEBUG_FS \
    --set-val NR_CPUS 4 -d WERROR
make ARCH=arm64 olddefconfig
for flag in BUG PAGE_POOL PROVE_LOCKING DEBUG_ATOMIC_SLEEP DMA_API_DEBUG DMA_API_DEBUG_SG \
        DEBUG_VM DEBUG_PAGEALLOC DEBUG_PAGEALLOC_ENABLE_DEFAULT \
        FAULT_INJECTION FAIL_PAGE_ALLOC FAULT_INJECTION_DEBUG_FS; do
    grep -qx "CONFIG_${flag}=y" .config || { echo "Missing $flag" >&2; exit 1; }
done
make ARCH=arm64 -j"${JOBS:-2}" Image modules
