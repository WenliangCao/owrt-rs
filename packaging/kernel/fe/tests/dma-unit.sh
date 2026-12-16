#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
src=$(CDPATH='' cd -- "$(dirname -- "$0")/../src" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
cat > "$tmp/main.rs" <<RS
#![deny(unsafe_op_in_unsafe_fn)]
type Ptr = *mut core::ffi::c_void;
#[path = "$src/dma.rs"]
mod dma;
RS
"${RUSTC:-rustc}" --edition 2024 -D warnings --test "$tmp/main.rs" -o "$tmp/test"
"$tmp/test"
"${RUSTC:-rustc}" --edition 2024 -D warnings --crate-type=staticlib \
    -Cpanic=abort -Copt-level=2 "$tmp/main.rs" -o "$tmp/libdma.a"
"${CC:-cc}" -std=c11 -Wall -Wextra -Werror -Wno-unused-parameter \
    "$src/../tests/dma-fault.c" "$tmp/libdma.a" -o "$tmp/fault"
"$tmp/fault"

# Optional: exercise the exact no_std kernel-target object through the C ABI.
# FE_SYSROOT points at the matching soft-float core sysroot; CROSS_COMPILE is
# the SDK compiler prefix. No kernel module, physical device or network needed.
if [ -n "${FE_SYSROOT:-}" ] && [ -n "${CROSS_COMPILE:-}" ]; then
    sed '1i #![no_std]' "$tmp/main.rs" > "$tmp/kernel.rs"
    "${RUSTC:-rustc}" --edition 2024 -D warnings --crate-type=lib \
        --target=aarch64-unknown-none-softfloat --sysroot="$FE_SYSROOT" \
        -Cpanic=abort -Copt-level=2 -Cforce-frame-pointers=yes \
        -Cforce-unwind-tables=no -Cno-redzone=yes -Crelocation-model=static \
        --emit=obj "$tmp/kernel.rs" -o "$tmp/dma.o"
    "${CROSS_COMPILE}gcc" -static -std=c11 -Wall -Wextra -Werror \
        -Wno-unused-parameter "$src/../tests/dma-fault.c" "$tmp/dma.o" -o "$tmp/fault-arm"
    "${QEMU_AARCH64:-qemu-aarch64}" "$tmp/fault-arm"
fi
