#!/bin/bash
# Boot an AX3000T sysupgrade image's own kernel on QEMU virt with its whole
# root as the initramfs, run the root's kmodloader over modules-boot.d and
# modules.d as preinit and boot do, and report what loaded. No radio, no
# switch: this proves the kernel and its module set fit together, nothing
# about Wi-Fi. Console goes to ramoops in the last 2 MiB of guest RAM, the
# approach of #84's product-boot.sh (the filogic kernel has no virt UART).
#   wed-boot.sh HOST IMAGE OUT    HOST = SDK staging_dir/host (unsquashfs4)
set -euo pipefail; umask 022
H=$(realpath "$1") I=$(realpath "$2") O=$(realpath -m "$3")
B=sysupgrade-xiaomi_mi-router-ax3000t
mkdir -m 700 "$O"; cd "$O"
tar -xf "$I"
dumpimage -T flat_dt -p 0 -o kernel.lzma $B/kernel > /dev/null
xz -dc --format=lzma kernel.lzma > Image
sudo "$H/bin/unsquashfs4" -no-progress -d root $B/root > /dev/null
sudo tee root/init > /dev/null <<'EOF'
#!/bin/sh
mount -t devtmpfs devtmpfs /dev 2>/dev/null || mount -t tmpfs tmpfs /dev
[ -c /dev/kmsg ] || mknod /dev/kmsg c 1 11; [ -c /dev/null ] || mknod /dev/null c 1 3
mount -t proc proc /proc; mount -t sysfs sysfs /sys; mount -t tmpfs tmpfs /tmp
mount -t debugfs debugfs /sys/kernel/debug 2>/dev/null
echo WED-BOOT-START "$(uname -r)" > /dev/kmsg
/sbin/kmodloader /etc/modules-boot.d/ > /dev/kmsg 2>&1
/sbin/kmodloader > /dev/kmsg 2>&1
echo "WED-BOOT-LSMOD $(cut -d' ' -f1 /proc/modules | sort | tr '\n' ' ')" > /dev/kmsg
echo "WED-BOOT-WEDPARAM $(cat /sys/module/mt7915e/parameters/wed_enable 2>&1)" > /dev/kmsg
echo "WED-BOOT-TAINT $(cat /proc/sys/kernel/tainted)" > /dev/kmsg
grep -E 'MemTotal|MemAvailable|Unevictable' /proc/meminfo | tr -s ' ' | sed 's/^/WED-BOOT-MEM /' > /dev/kmsg
echo WED-BOOT-END > /dev/kmsg
poweroff -f
EOF
sudo chmod 755 root/init
(cd root && sudo find . | sudo cpio -o -H newc --quiet) > root.cpio
qemu=(qemu-system-aarch64 -cpu cortex-a53 -smp 2 -m 256M -nographic -no-reboot -nodefaults -nic none)
"${qemu[@]}" -machine virt,dumpdtb=virt.dtb > /dev/null
node=/reserved-memory/ramoops@4fe00000
fdtput -cp virt.dtb "$node"
fdtput -t i virt.dtb /reserved-memory '#address-cells' 2
fdtput -t i virt.dtb /reserved-memory '#size-cells' 2
fdtput virt.dtb /reserved-memory ranges
fdtput -t s virt.dtb "$node" compatible ramoops
fdtput -tx virt.dtb "$node" reg 0 4fe00000 0 100000
fdtput -tx virt.dtb "$node" console-size 80000
fdtput -tx virt.dtb "$node" record-size 80000
: > ram; truncate -s 256M ram
timeout 180 "${qemu[@]}" -machine virt,memory-backend=mem \
	-object memory-backend-file,id=mem,size=256M,mem-path=ram,share=on \
	-dtb virt.dtb -kernel Image -initrd root.cpio \
	-append 'rdinit=/init printk.devkmsg=on panic=1 loglevel=8' || echo "qemu exit $?"
dd if=ram bs=1M skip=254 count=1 status=none | strings > messages
sudo rm -rf root root.cpio ram kernel.lzma $B
grep -E 'WED-BOOT|Unknown symbol|WARNING:|BUG:|Oops:|Kernel panic|disagrees about version|invalid module format' messages || true
grep -q WED-BOOT-END messages
