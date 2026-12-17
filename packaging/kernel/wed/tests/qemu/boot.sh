#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Run the module in an isolated ARM64 virt guest. No disk or NIC is exposed.
set -eu
linux=$(realpath "${1:?QEMU guest kernel}")
module=$(realpath "${2:?ARM64 kernel module to install in initramfs}")
init=$(realpath "${3:?statically linked ARM64 init}")
marker=${4:?success marker emitted by init}
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
cp "$module" "$init" "$out/"
if [ "$#" -ge 5 ]; then cp "$5" "$out/"; fi
cd "$out"
cat > contents <<CONTENTS
dir /dev 0755 0 0
nod /dev/console 0600 0 0 c 5 1
dir /sys 0755 0 0
dir /proc 0755 0 0
dir /debug 0755 0 0
file /init ${init##*/} 0755 0 0
file /${module##*/} ${module##*/} 0600 0 0
CONTENTS
if [ "$#" -ge 5 ]; then
    printf 'file /%s %s 0600 0 0\n' "${5##*/}" "${5##*/}" >> contents
fi
"$linux/usr/gen_init_cpio" contents > root.cpio
status=0
limit=120
if grep -qx CONFIG_KASAN=y "$linux/.config"; then limit=480; fi
timeout "$limit" qemu-system-aarch64 -machine virt -cpu cortex-a53 -smp 2 -m 512M \
    -nographic -no-reboot -nodefaults -serial stdio -nic none \
    -kernel "$linux/arch/arm64/boot/Image" -initrd root.cpio \
    -append "console=ttyAMA0 rdinit=/init panic_on_warn=1 panic=-1 ${WED_INIT_ARG:+-- $WED_INIT_ARG}" > console 2>&1 || status=$?
tr -d '\r' < console > log
if [ "$status" -ne 0 ] || ! grep -Fxq -- "$marker" log || \
        ! grep -q 'Lock dependency validator' log || \
        grep -Eq 'WED-FAIL|UBSAN:|KASAN:|WARNING:|BUG:|Oops:|Kernel panic|lockdep is turned off|DMA-API: .*disabled' log; then
    cat log
    exit 1
fi
grep -E 'WED|Lock dependency validator|DMA-API:' log
