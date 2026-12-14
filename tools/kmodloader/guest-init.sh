#!/bin/sh
# PID 1 in an isolated initramfs only. No shell is exposed.
[ "$$" = 1 ] && [ -f /owrt-kmod-guest ] || exit 98
export PATH=/sbin:/bin LC_ALL=C
bb=/bin/busybox
stop() {
    echo "KM:halt:$1"
    "$bb" poweroff -f
    exit 97
}
"$bb" mount -t proc proc /proc || stop proc
"$bb" mount -t sysfs sysfs /sys || stop sys
[ "$("$bb" uname -r)" = 6.12.112 ] || stop release
check() {
    expected=$1
    shift
    "$@" >/out 2>/err
    code=$?
    echo "KM:rc:$code:$*"
    "$bb" sha256sum /out /err | while read -r hash path; do echo "KM:hash:$hash:$path"; done
    [ "$code" = "$expected" ] || { "$bb" cat /out /err; stop status; }
}
mods() {
    names=$("$bb" awk '{print $1}' /proc/modules | "$bb" sort | "$bb" xargs)
    echo "KM:modules:$names"
    [ "$names" = "$*" ] || stop state
}
mods
check 0 /sbin/kmodloader /etc/modules-boot.d/
mods crc_ccitt
# An extroot-style prefix with the module available only under the
# alternate library directory. Both paths live solely in this ramdisk.
"$bb" mkdir -p /overlay/etc/modules-boot.d /overlay/lib/modules/6.12.112 || stop mkdir
"$bb" mv /lib/modules/6.12.112/slhc.ko /overlay/lib/modules/6.12.112/ || stop stage
echo slhc >/overlay/etc/modules-boot.d/05-slhc
export LD_LIBRARY_PATH=/overlay/lib
check 0 /sbin/kmodloader /overlay/etc/modules-boot.d/
mods crc_ccitt slhc
check 0 /sbin/modinfo slhc
"$bb" grep -q '^filename:.*\/overlay/lib/modules/6.12.112/slhc.ko' /out || stop overlay-path
check 0 /sbin/rmmod slhc
unset LD_LIBRARY_PATH
"$bb" mv /overlay/lib/modules/6.12.112/slhc.ko /lib/modules/6.12.112/ || stop unstage
mods crc_ccitt
check 255 /sbin/insmod crc-ccitt
check 0 /sbin/rmmod crc-ccitt
mods
check 0 /sbin/insmod /lib/modules/6.12.112/crc-ccitt.ko
mods crc_ccitt
check 0 /sbin/lsmod
check 0 /sbin/rmmod crc_ccitt
check 255 /sbin/rmmod crc_ccitt
check 0 /sbin/modprobe kvm
check 255 /sbin/rmmod kvm
check 0 /sbin/modinfo kvm
check 0 /sbin/modinfo ppp_generic
check 255 /sbin/modprobe -q not-a-module
check 255 /sbin/modprobe -x
check 255 /sbin/modprobe
check 255 /sbin/insmod pppoe
mods
check 0 /sbin/modprobe -v net-pf-24-proto-0
mods ppp_generic pppoe pppox slhc
check 0 /sbin/modprobe -qa slhc ppp_generic pppox pppoe
check 0 /sbin/lsmod
check 0 /sbin/rmmod pppoe
check 0 /sbin/rmmod pppox
check 0 /sbin/rmmod ppp_generic
check 0 /sbin/rmmod slhc
mods
echo 'blacklist pppoe' >/etc/modules.conf
check 0 /sbin/kmodloader
mods crc_ccitt
: >/etc/modules.conf
check 0 /sbin/kmodloader
mods crc_ccitt ppp_generic pppoe pppox slhc
check 0 /sbin/kmodloader
mods crc_ccitt ppp_generic pppoe pppox slhc
# Verify refusal by the kernel without changing its signature or version policy.
check 0 /sbin/rmmod crc_ccitt
echo 1 >/proc/sys/kernel/modules_disabled || stop policy
check 255 /sbin/insmod crc-ccitt
check 255 /sbin/modprobe crc_ccitt
check 255 /sbin/rmmod pppoe
check 0 /sbin/kmodloader
mods ppp_generic pppoe pppox slhc
export PREINIT=1
check 255 /sbin/modprobe missing-before-init
"$bb" dmesg > /messages || stop dmesg
"$bb" sed -n -e 's/^.*kmodloader: /KM:log:kmodloader: /p' -e 's/^.*modprobe: /KM:log:modprobe: /p' /messages >/logs
"$bb" grep -q '^KM:log:kmodloader: loading kernel modules from /etc/modules-boot.d/' /logs || stop early-log
"$bb" grep -q '^KM:log:modprobe: failed to find a module named missing-before-init' /logs || stop preinit-log
"$bb" cat /logs
stop ok
