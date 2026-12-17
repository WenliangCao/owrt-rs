#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-only
# Run only in a disposable virt guest, without a network interface or disk.
set -euo pipefail
guest=$(realpath "$1")
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for flag in ARM64 SMP MODULE_UNLOAD PROVE_LOCKING DMA_API_DEBUG DEBUG_ATOMIC_SLEEP; do
    grep -qx "CONFIG_$flag=y" "$guest/.config"
done
python3 "$here/../extract.py" "$guest" "$work"
cd "$work"
cp "$guest"/drivers/net/*/mediatek/mtk_eth_soc.h "$guest"/drivers/net/*/mediatek/mtk_ppe.h .
sed -i '/struct mtk_ppe {$/a\        spinlock_t flow_lock; bool running;' mtk_ppe.h
mkdir ppe_rs
cp -r "$here/../../../hw" ppe_rs/
cp "$here/mock.c" .
printf '#![no_std]\n#[path = "ppe_rs/hw/mod.rs"] mod hw;\n' > lib.rs
flags=()
if grep -qx CONFIG_KASAN=y "$guest/.config"; then
    for flag in OUTLINE GENERIC STACK VMALLOC; do grep -qx "CONFIG_KASAN_$flag=y" "$guest/.config"; done
    offset=$(sed -n 's/^CONFIG_KASAN_SHADOW_OFFSET=\(0x[0-9a-f]*\)$/\1/p' "$guest/.config")
    test -n "$offset"
    flags=(--sysroot="$guest/wed-sysroot" -Zsanitizer=kernel-address
        -Zsanitizer-recover=kernel-address -Cllvm-args=-asan-mapping-offset="$offset"
        -Cllvm-args=-asan-instrumentation-with-call-threshold=0 -Cllvm-args=-asan-stack=1
        -Cllvm-args=-asan-globals=1 -Cllvm-args=-asan-kernel-mem-intrinsic-prefix=1)
fi
cargo -V | grep -F huacnlee/cargo
rustc --edition=2024 --crate-type lib --emit=obj --target=aarch64-unknown-none-softfloat \
    -Dwarnings -Copt-level=2 -Cpanic=abort -Cforce-frame-pointers=yes -Cforce-unwind-tables=no \
    -Cno-redzone=yes -Crelocation-model=static "${flags[@]}" lib.rs -o core.o_shipped
if (( ${#flags[@]} )); then nm -u core.o_shipped | grep -E '__asan_(load|store)[0-9]+_noabort$'; fi
cat > Makefile <<'RULES'
ccflags-y += -Werror
obj-m := ppe_lifecycle.o
ppe_lifecycle-y := mock.o ppe_rs/hw/bridge.o core.o
RULES
make -C "$guest" ARCH=arm64 W=1 M="$PWD" modules
cc -static -O2 -Wall -Werror "$here/init.c" -o init
cat > contents <<'LIST'
dir /dev 0755 0 0
nod /dev/console 0600 0 0 c 5 1
file /init init 0755 0 0
file /ppe_lifecycle.ko ppe_lifecycle.ko 0600 0 0
LIST
"$guest/usr/gen_init_cpio" contents > root.cpio
status=0
timeout 300 qemu-system-aarch64 -machine virt -cpu cortex-a53 -smp 2 -m 512M \
    -nographic -no-reboot -nodefaults -serial stdio -nic none \
    -kernel "$guest/arch/arm64/boot/Image" -initrd root.cpio \
    -append 'console=ttyAMA0 rdinit=/init panic_on_warn=1 panic=-1' > console 2>&1 || status=$?
tr -d '\r' < console > log
if (( status )) || ! grep -qx 'PPE-HW-PASS' log || ! grep -q 'Lock dependency validator' log || \
        [[ $(grep -c 'PPE-HW loaded' log) != 2 ]] || \
        grep -Eq 'PPE-HW-FAIL|UBSAN:|KASAN:|WARNING:|BUG:|Oops:|Kernel panic|lockdep is turned off|DMA-API: .*disabled' log; then
    cat log
    exit 1
fi
grep -E 'PPE-HW|PPE table busy|Lock dependency validator|DMA-API:' log
