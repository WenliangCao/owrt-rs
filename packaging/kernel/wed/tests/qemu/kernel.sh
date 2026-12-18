#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Build in a new private copy, preserving the source tree and product .config.
set -eu
linux=$(realpath "${1:?OpenWrt-patched Linux 6.12.112}")
guest=$(realpath -m "${2:?new ARM64 guest kernel directory}")
case "$guest/" in "$linux/"*) echo 'Guest directory must be outside Linux source' >&2; exit 1 ;; esac
here=$(realpath "$(dirname "$0")")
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
extra=
case ${3:-} in
    '') ;;
    --kasan)
        scripts/config -d SLUB_TINY -e KASAN -e KASAN_GENERIC -e KASAN_OUTLINE \
            -e KASAN_VMALLOC -e UBSAN -e UBSAN_BOUNDS
        extra='KASAN_GENERIC KASAN_VMALLOC UBSAN_BOUNDS' ;;
    *) echo 'Expected --kasan' >&2; exit 2 ;;
esac
make ARCH=arm64 olddefconfig
for flag in BUG PAGE_POOL PROVE_LOCKING DEBUG_ATOMIC_SLEEP DMA_API_DEBUG DMA_API_DEBUG_SG \
        DEBUG_VM DEBUG_PAGEALLOC DEBUG_PAGEALLOC_ENABLE_DEFAULT \
        FAULT_INJECTION FAIL_PAGE_ALLOC FAULT_INJECTION_DEBUG_FS $extra; do
    grep -qx "CONFIG_${flag}=y" .config || { echo "Missing $flag" >&2; exit 1; }
done
make ARCH=arm64 -j"${JOBS:-2}" Image modules

if [ "${3:-}" = --kasan ]; then
    # The prebuilt target libraries have a different sanitizer ABI. Only
    # use these metadata and inline definitions for the isolated guest.
    # shellcheck source=/dev/null
    . "$here/rust.sh"
    flags=$(wed_guest_flags "$guest")
    target=aarch64-unknown-none-softfloat
    lib=$guest/wed-sysroot/lib/rustlib/$target/lib
    mkdir -p "$lib"
    for crate in core compiler_builtins; do
        cargo -V | grep -F huacnlee/cargo
        case "$crate" in
            core) edition=2024; src=$(rustc --print sysroot)/lib/rustlib/src/rust/library/core/src/lib.rs ;;
            compiler_builtins) edition=2021; src=rust/compiler_builtins.rs ;;
        esac
        # shellcheck disable=SC2086
        rustc --crate-name "$crate" --edition="$edition" --crate-type=rlib --target "$target" \
            $flags -Cpanic=abort -Copt-level=2 "$src" --out-dir "$lib"
    done
fi
