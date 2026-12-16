#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Test-only module; an ordinary precompiled core has the wrong KASAN ABI.
# Match the kernel's generic outline profile, including stack and vmalloc.
set -euo pipefail
linux=$1
m=$2
rustsrc=$3
cross=${CROSS_COMPILE:?Filogic SDK compiler prefix}
check_options() {
    local feature
    for feature in KASAN_GENERIC KASAN_OUTLINE KASAN_STACK KASAN_VMALLOC PROVE_LOCKING \
        DEBUG_ATOMIC_SLEEP DMA_API_DEBUG DEBUG_PAGEALLOC UBSAN_BOUNDS; do
        grep -qx "CONFIG_$feature=y" "$linux/.config" || { echo "Missing $feature" >&2; exit 1; }
    done
}
check_options
offset=$(sed -n 's/^CONFIG_KASAN_SHADOW_OFFSET=\(0x[0-9a-f]*\)$/\1/p' "$linux/.config")
[[ -n $offset ]]
target=aarch64-unknown-none-softfloat
root="$m/diagnostic-sysroot"
flags=(--sysroot="$root" --target="$target" -Cpanic=abort -Copt-level=2
    -Zsanitizer=kernel-address -Zsanitizer-recover=kernel-address
    -Cllvm-args=-asan-mapping-offset="$offset" -Cllvm-args=-asan-instrumentation-with-call-threshold=0
    -Cllvm-args=-asan-stack=1 -Cllvm-args=-asan-globals=1
    -Cllvm-args=-asan-kernel-mem-intrinsic-prefix=1)
cargo -V | grep -F huacnlee/cargo
rustc -V | grep -F 'rustc 1.100.1 '
echo "7fa2b6310c255785f6567c5745b38a7c75070703f777d0c8c53a867019b31128  $rustsrc" | sha256sum -c -
lib=$root/lib/rustlib/$target/lib
mkdir -p "$lib" "$root/src"
tar -xJf "$rustsrc" -C "$root/src" --strip-components=6 rust-src-1.100.1/rust-src/lib/rustlib/src/rust/library
RUSTC_BOOTSTRAP=1 rustc --crate-name core --edition=2024 --crate-type=rlib \
    "${flags[@]}" "$root/src/library/core/src/lib.rs" --out-dir "$lib"
RUSTC_BOOTSTRAP=1 rustc --crate-name compiler_builtins --edition=2021 --crate-type=rlib \
    "${flags[@]}" "$linux/rust/compiler_builtins.rs" --out-dir "$lib"
obj=$m/instrumented.o_shipped
RUSTC_BOOTSTRAP=1 rustc --edition=2024 --crate-name=mtk_ppe_rs --crate-type=lib \
    "${flags[@]}" --emit=obj -Dwarnings -Cforce-frame-pointers=yes \
    -Cforce-unwind-tables=no -Cno-redzone=yes -Crelocation-model=static \
    "$m/ppe_rs/src/lib.rs" -o "$obj"
"${cross}nm" -u "$obj" > "$obj.imports"
# A C-only diagnostic would say little about Rust's raw pointer boundary.
for op in load store; do
    grep -E " U __asan_${op}[[:digit:]]+_noabort$" "$obj.imports"
done
awk '$NF !~ /^(ppe_os_[a-z0-9_]+|__asan_[a-zA-Z0-9_]+|memcpy|memcmp|memset|memmove)$/ { print; exit 1 }' "$obj.imports"
