#!/bin/sh
# PID 1 of a fresh, unnamed test machine only.
[ "$$" = 1 ] && [ -f /owrt-guest-fstools ] || exit 125
set -ex
export PATH=/bin:/sbin
mount -t proc proc /proc
mount -t sysfs sys /sys
mount -t devtmpfs dev /dev
mount -t tmpfs tmpfs /tmp
for arg in $(cat /proc/cmdline); do
    case "$arg" in lab=*) lab=$(echo "$arg" | /bin/busybox cut -d= -f2);; type=c) type=c;; type=rust) type=rust;; type=image-*) type="$arg";; esac
done
[ -n "$lab" ] && [ -n "$type" ] || exit 125
mkdir -p /lib/modules/6.12.117+deb13-arm64
for mod in @MODULES@; do
    case "$mod:$lab" in overlay:no-overlay|overlay:no-overlay-first) continue;; esac
    insmod /modules/$mod.ko
done
case "$lab" in
    gpt-*) [ "$(cat /sys/class/block/vda/size)" = 393216 ] || exit 125;;
    *) [ "$(cat /sys/class/block/vda/size)" = 131072 ] || exit 125;;
esac
case "$lab" in
gpt-*)
   grep -q '^PARTNAME=rootfs$' /sys/class/block/vda1/uevent || exit 125
   grep -q '^PARTNAME=rootfs_data$' /sys/class/block/vda2/uevent || exit 125
   [ "$(cat /sys/class/block/vda2/start)" = 16384 ] || exit 125
   for mod in crc32_generic lz4_compress lz4hc_compress f2fs; do insmod /modules/$mod.ko; done
   case "$lab" in
       gpt-blank) dd if=/boot.sqfs of=/dev/vda1 bs=4096;;
       gpt-first) /sbin/mkfs.f2fs -f -q -O extra_attr,compression /dev/vda2;;
   esac
   mount -t squashfs -o ro /dev/vda1 /new
   ;;
mtd-*)
   [ "$(cat /sys/class/block/vdb/size)" = 16384 ] || exit 125
   if [ "$lab" = mtd-blank ]; then
       dd if=/boot.sqfs of=/dev/vda bs=4096
   fi
   insmod /modules/block2mtd.ko block2mtd=/dev/vda,131072,rootfs block2mtd=/dev/vdb,131072,rootfs_data
   [ "$(cat /sys/class/mtd/mtd1/name)" = rootfs_data ] || exit 125
   if [ "$lab" = mtd-first ]; then
       # Explicit fixture provisioning. The candidate itself must never
       # infer formatting permission from an all-FF raw flash header.
       mount -t jffs2 /dev/mtdblock1 /stage
       mkdir /stage/upper /stage/upper/etc
       echo preserved > /stage/upper/etc/mtd-fixture
       sync
       umount /stage
   fi
   length=$(/bin/busybox wc -c </boot.sqfs)
   dd if=/dev/mtd0 of=/tmp/verified bs=4096 count="$((length / 4096))"
   /bin/busybox cmp /tmp/verified /boot.sqfs
   /bin/busybox rm /tmp/verified
   mount -t squashfs -o ro /dev/mtdblock0 /new
   ;;
tail-*)
   if [ "$lab" != tail-driver ]; then insmod /modules/crc32c_generic.ko; fi
   for mod in mbcache jbd2 ext4; do insmod /modules/$mod.ko; done
   insmod /modules/loop.ko max_loop=8
   if [ "$lab" = tail-first ]; then
       dd if=/boot.sqfs of=/dev/vda bs=4096
       length=$(/bin/busybox wc -c </boot.sqfs)
       # A private guest tmpfs fixture appended after the actual ROM.
       dd if=/dev/zero of=/tmp/blank bs=65536 count=256
       /sbin/mke2fs -q -F -t ext4 /tmp/blank
       dd if=/tmp/blank of=/dev/vda bs=65536 seek=$(((length + 65535) / 65536)) conv=notrunc
       /bin/busybox rm /tmp/blank
       sync
   fi
   mount -t squashfs -o ro /dev/vda /new
   ;;
*)
insmod /modules/block2mtd.ko block2mtd=/dev/vda,131072,ubi
ubiattach -m 0
case "$lab" in
first|provision|space|nand|image-first|no-overlay-first)
   if [ "$lab" = image-first ]; then
       ubimkvol /dev/ubi0 -N rootfs -s 16MiB
   else
       ubimkvol /dev/ubi0 -N rootfs -s 6MiB
   fi
   ubiupdatevol /dev/ubi0_0 /boot.sqfs
   if [ "$lab" = space ]; then
       ubimkvol /dev/ubi0 -N rootfs_data -s 6MiB
   else
       ubimkvol /dev/ubi0 -N rootfs_data -m
   fi
   ;;
esac
# Verify the UBI character-device payload before making a second block
# layer over the virtual block2mtd disk. This also primes the backing
# pages for the stacked block reader; not a cold NAND timing experiment.
length=$(/bin/busybox wc -c </boot.sqfs)
[ "$((length % 4096))" = 0 ] || exit 125
dd if=/dev/ubi0_0 of=/tmp/verified bs=4096 count="$((length / 4096))"
/bin/busybox cmp /tmp/verified /boot.sqfs
/bin/busybox rm /tmp/verified
ubiblock --create /dev/ubi0_0
mount -t squashfs -o ro /dev/ubiblock0_0 /new
   ;;
esac
case "$lab" in
    image-first|image-next)
        cat /profile >/tmp/probe
        echo guest >/tmp/owrt-guest-fstools
        ;;
esac
for d in dev sys tmp proc; do mount -o move /$d /new/$d; done
case "$lab" in
    image-first|image-next)
        exec switch_root /new /bin/sh /tmp/probe "$lab" "${type#type=image-}"
        ;;
esac
exec switch_root /new /run "$lab" "$type"
