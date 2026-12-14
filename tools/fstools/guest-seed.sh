#!/bin/sh
# Synthetic data in one guest-only RAM disk. No seed contents or logs out.
[ "$$" = 1 ] && [ -f /tmp/owrt-guest-fstools ] || exit 125
exec 3>/dev/console >/dev/null 2>&1
export PATH=/bin:/sbin:/usr/sbin:/usr/bin PREINIT=1
phase=$2
case "$1/$phase" in image-first/create|image-next/request|image-next/cleared) ;; *) exit 125;; esac
grep -q "lab=$1 type=image-$phase" /proc/cmdline || exit 125
[ "$(cat /sys/class/block/vda/size)" = 131072 ] || exit 125
grep -q '^/dev/ubiblock0_0 / squashfs ro' /proc/mounts || exit 125
say() { echo "FS:seed:$1" >&3; }
trap 'say failed; poweroff -f' EXIT
base=/usr/libexec/owrt-entropy
[ "$(readlink "$base/current")" = stock ] || exit 1
. /lib/functions/preinit.sh
boot_hook_init preinit_main
boot_hook_init preinit_mount_root
. /lib/preinit/80_mount_root
. /lib/preinit/81_urandom_seed
[ "$preinit_main_hook" = "do_mount_root do_urandom_seed" ] || exit 1
boot_run_hook preinit_main
set -e
[ "$PI_RAN_do_mount_root" = 1 ]
[ "$PI_RAN_do_urandom_seed" = 1 ]
grep -q '^overlayfs:/overlay / overlay rw,noatime' /proc/mounts
grep -q '^/dev/ubi0_1 /overlay ubifs rw,noatime' /proc/mounts
[ ! -L /overlay/.owrt-reset-v1 ]
say hooks
metadata() {
    line=$(ls -ldn "$1")
    set -- $line
    [ "$1" = -rw------- ] && [ "$2" = 1 ] && [ "$3" = 0 ] && [ "$4" = 0 ] && [ "$5" = 512 ]
}
config() {
    printf "config system\n option urandom_seed '/etc/%s.seed'\n" "$1" >/etc/config/system
    [ "$(uci -q get 'system.@system[0].urandom_seed')" = "/etc/$1.seed" ]
}
case "$phase" in
create)
    [ "$(readlink /overlay/.fs_state)" = 1 ]
    /sbin/mount_root done
    [ "$(readlink /overlay/.fs_state)" = 2 ]
    /usr/sbin/owrt-select-entropy native
    [ "$(readlink "$base/current")" = native ]
    config custom
    /sbin/urandom_seed
    metadata /etc/custom.seed || exit 1
    metadata /overlay/upper/etc/custom.seed || exit 1
    metadata /etc/urandom.seed || exit 1
    say saved
    ;;
request)
    [ "$(readlink "$base/current")" = native ]
    metadata /etc/custom.seed || exit 1
    [ "$(readlink /overlay/.fs_state)" = 2 ]
    config new
    [ ! -e /etc/new.seed ]
    /sbin/factoryreset -y
    [ -L /overlay/.owrt-reset-v1 ]
    [ "$(readlink /overlay/.fs_state)" = 2 ]
    metadata /etc/custom.seed || exit 1
    result=0
    /sbin/urandom_seed || result=$?
    [ "$result" = 1 ]
    [ ! -e /etc/new.seed ]
    [ ! -e /overlay/upper/etc/new.seed ]
    say refused
    ;;
cleared)
    [ "$(readlink "$base/current")" = stock ]
    [ "$(readlink /overlay/.fs_state)" = 1 ]
    for path in /etc/custom.seed /etc/new.seed /etc/urandom.seed; do
        [ ! -e "$path" ]
        [ ! -e "/overlay/upper$path" ]
    done
    /sbin/mount_root done
    [ "$(readlink /overlay/.fs_state)" = 2 ]
    say factory
    ;;
esac
sync
trap - EXIT
say ok
poweroff -f
