#!/bin/sh
# A separate PID 1 on an unmodified SDK SquashFS. Only the initramfs can
# supply this script and marker. No procd, networking or device passthrough.
[ "$$" = 1 ] && [ -f /tmp/owrt-guest-fstools ] || exit 125
set -e
export PATH=/bin:/sbin:/usr/bin:/usr/sbin
mode=$1
profile=$2
grep -q "lab=$mode" /proc/cmdline || exit 125
grep -q '^/dev/ubiblock0_0 / squashfs ro' /proc/mounts || exit 125
[ "$(cat /sys/class/block/vda/size)" = 131072 ] || exit 125
trap 'echo FS:failed; poweroff -f' EXIT
case "$profile" in
baseline) [ -e /lib/libfstools.so ];;
fallback) [ -e /lib/libfstools.so ] && [ -x /usr/libexec/owrt-stock/sbin/mount_root ] || exit 1;;
native-only|split|matched|shared) [ ! -e /lib/libfstools.so ];;
*) exit 125;;
esac
export INITRAMFS=1 PREINIT=1
. /lib/preinit/80_mount_root
boot_run_hook() { [ "$1" = preinit_mount_root ]; }
# do_mount_root's last command is a conditional, false without a backup.
# Verify the actual root, backing, immutable ROM, state and restored payload.
do_mount_root || [ ! -f /sysupgrade.tgz ]
grep -q '^overlayfs:/overlay / overlay rw,noatime' /proc/mounts
grep -q '^/dev/ubi0_1 /overlay ubifs rw,noatime' /proc/mounts
grep -q '^/dev/ubiblock0_0 /rom squashfs ro' /proc/mounts
/sbin/mount_root done
[ "$(readlink /overlay/.fs_state)" = 2 ]
[ ! -e /rom/etc/owrt-fstools-test ]
case "$mode" in
image-first)
    echo saved > /etc/owrt-fstools-test
    [ "$(cat /overlay/upper/etc/owrt-fstools-test)" = saved ]
    mkdir -p /tmp/saved/etc
    echo archive > /tmp/saved/etc/owrt-fstools-restore
    tar czf /sysupgrade.tgz -C /tmp/saved etc/owrt-fstools-restore
    sync
    /sbin/jffs2reset -ky
    if [ "$profile" != baseline ]; then
        [ -L /overlay/.owrt-reset-v1 ]
        [ "$(cat /etc/owrt-fstools-test)" = saved ]
    fi
    ;;
image-next)
    [ ! -e /etc/owrt-fstools-test ]
    [ ! -L /overlay/.owrt-reset-v1 ]
    [ "$(cat /etc/owrt-fstools-restore)" = archive ]
    if [ "$profile" = fallback ]; then
        result=0
        printf n | /usr/libexec/owrt-stock/sbin/factoryreset || result=$?
        [ "$result" = 255 ]
    fi
    if [ "$profile" = shared ] || [ "$profile" = matched ]; then
        /sbin/uci -q show dhcp >/dev/null
    fi
    ;;
*) exit 125;;
esac
trap - EXIT
sync
echo "FS:profile:$profile"
echo "FS:ok:$mode"
poweroff -f
