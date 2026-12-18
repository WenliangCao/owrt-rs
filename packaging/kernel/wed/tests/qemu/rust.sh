# SPDX-License-Identifier: GPL-2.0-only
# shellcheck shell=sh
# Source from the ARM64 guest fixtures. Match scripts/Makefile.kasan for
# the pinned generic, outline guest. Never add unstable flags to products.
wed_guest_flags() {
    if ! grep -qx CONFIG_KASAN=y "$1/.config"; then return; fi
    for option in GENERIC OUTLINE STACK VMALLOC; do
        grep -qx "CONFIG_KASAN_$option=y" "$1/.config" || exit 1
    done
    offset=$(sed -n 's/^CONFIG_KASAN_SHADOW_OFFSET=\(0x[0-9a-f]*\)$/\1/p' "$1/.config")
    test -n "$offset" || exit 1
    echo "--sysroot=$1/wed-sysroot" \
        "-Zsanitizer=kernel-address -Zsanitizer-recover=kernel-address -Cllvm-args=-asan-mapping-offset=$offset" \
        -Cllvm-args=-asan-instrumentation-with-call-threshold=0 -Cllvm-args=-asan-stack=1 \
        -Cllvm-args=-asan-globals=1 \
        -Cllvm-args=-asan-kernel-mem-intrinsic-prefix=1
}

wed_check_rust_object() {
    if grep -qx CONFIG_KASAN=y "$1/.config"; then
        nm -u "$2" | grep -E ' U __asan_(load|store)[[:digit:]]+_noabort$' || exit 1
    fi
}
