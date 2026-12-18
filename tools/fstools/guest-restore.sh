#!/bin/sh
# PID 1 of a disposable ARM guest. No real flash, reset or firmware writes.
[ "$$" = 1 ] && [ -f /owrt-guest-fstools ] || exit 125
set -e
export PATH=/bin:/sbin:/usr/bin PREINIT=1
phase=$1
grep -q "lab=$phase type=$2" /proc/cmdline || exit 125
grep -q '^/dev/ubiblock0_0 / squashfs ro' /proc/mounts || exit 125
[ "$(cat /sys/class/block/vda/size)" = 131072 ] || exit 125
trap 'echo FS:failed; poweroff -f' EXIT
halt() { sync; echo "FS:ok:$phase"; trap - EXIT; poweroff -f; }
. /lib/functions.sh
. /lib/functions/preinit.sh
boot_hook_init preinit_main
boot_hook_init preinit_mount_root
. /lib/preinit/80_mount_root
saved=/.owrt-restore/sysupgrade.tgz
tmp=/tmp/sysupgrade.tar
fixed=0
[ ! -e /etc/restore-fixed ] || fixed=1

# Observe success at the external rc.common entry and at the LED callback.
finish() {
    rm -f /tmp/led /tmp/local
    result=0
    /etc/init.d/done boot || result=$?
    if [ "$1" = ok ]; then
        [ "$result" = 0 ]
        [ "$(cat /tmp/led)" = "done" ]
        [ -f /tmp/local ]
    else
        [ "$result" != 0 ]
        [ ! -e /tmp/led ]
        [ ! -e /tmp/local ]
    fi
}
instrument() {
    echo 'set_state() { echo "$1" > /tmp/led; }' > /etc/diag.sh
    echo 'touch /tmp/local' > /etc/rc.local
}
check_archive() {
    [ -s "$1" ]
    [ "$(sha256sum "$1" | cut -d' ' -f1)" = "$(cat "$2")" ]
}

if [ "$phase" = restore-ram ]; then
    /sbin/mount_root ram
    grep -q '^overlayfs:/tmp/root / overlay rw' /proc/mounts
    instrument
    tar cf "$tmp" -C /etc rom-proof
    mount_root() { [ "$1" = start ]; }
    rc=0
    do_mount_root || rc=$?
    if [ "$fixed" = 1 ]; then
        [ "$rc" != 0 ]
        finish fail
        [ -s "$tmp" ]
        [ ! -e /rom-proof ]
    else
        finish ok
        [ ! -e "$tmp" ]
        [ -s /rom-proof ]
    fi
    echo FS:ram
    halt
fi

if [ "$phase" = first ]; then
    # Start on a fresh rootfs_data volume. No pre-existing .fs_state.
    mkdir -p /tmp/archive/etc
    echo initial > /tmp/archive/etc/initial
    echo 'restored:x:2:2:lab:/:/bin/false' >/tmp/archive/etc/passwd
    mount -t ubifs /dev/ubi0_1 /stage
    tar czf /stage/sysupgrade.tgz -C /tmp/archive etc/initial etc/passwd
    sha256sum /stage/sysupgrade.tgz | cut -d' ' -f1 >/tmp/fresh-digest
    umount /stage
fi
rc=0
do_mount_root || rc=$?
grep -q '^/dev/ubi0_1 /overlay ubifs rw' /proc/mounts
grep -q '^overlayfs:/overlay / overlay rw' /proc/mounts
if [ "$phase" = restore-recover ]; then
    # C may clear ordinary files on a pending volume. Both variants must
    # keep the original archive and decline to claim a successful recovery.
    [ "$fixed" = 1 ]
    [ "$rc" != 0 ]
    [ ! -e /sysupgrade.tgz ]
    [ "$(tar xOzf "$saved" etc/initial)" = initial ]
    instrument
    finish fail
    echo "FS:retained:$(sha256sum "$saved" | cut -d' ' -f1)"
    halt
fi
[ "$(cat /etc/initial)" = initial ]
grep -q '^fixture:' /etc/passwd
grep -q '^restored:' /etc/passwd
if grep -q 'point=restore-before-done' /proc/cmdline; then
    [ "$fixed" = 1 ]
    [ "$rc" = 0 ]
    # C removes its own pending link during first-boot cleanup.
    case "$2" in
        c) [ ! -L /overlay/.fs_state ] ;;
        rust) [ "$(readlink /overlay/.fs_state)" = 1 ] ;;
        *) exit 1 ;;
    esac
    check_archive "$saved" /tmp/fresh-digest
    echo "FS:source:$(cat /tmp/fresh-digest)"
    echo FS:CUT:restore-before-done
    while :; do sleep 1; done
fi
instrument
if [ "$phase" = restore-next ]; then
    [ "$(cat /etc/from-archive)" = edited ]
    if [ "$fixed" = 1 ]; then
        [ "$rc" != 0 ]
        finish fail
        check_archive "$saved" /etc/input
    else
        finish ok
    fi
    echo FS:readback
    halt
fi
[ "$rc" = 0 ]
finish ok
[ "$(readlink /overlay/.fs_state)" = 2 ]
[ ! -e /sysupgrade.tgz ]
[ ! -e /.owrt-restore ]
[ ! -e /tmp/.owrt-restore ]
echo FS:fresh-volume

# The rest of this boot reuses the mounted volume. Stub start only.
# S95 calls the real mount_root unless testing done-fail or unready.
mount_root() { [ "$1" = start ]; }
mkdir -p /etc/collision /tmp/reject
echo keep > /etc/collision/child
echo original > /tmp/archive/etc/from-archive
echo blocked > /tmp/archive/etc/collision
echo second > /tmp/archive/etc/from-tmp
printf '#!/bin/sh\n[ "$1" = "done" ] && touch /tmp/done-failed\nexit 1\n' >/tmp/reject/mount_root
chmod 755 /tmp/reject/mount_root
for scenario in none both tmp-good done-fail truncated replace edit late tmp-only \
                vanished unready missing-receipt mixed-tmp mixed-tgz; do
    # Only synthesized fixtures in this guest. Leave the last case for reboot.
    rm -rf /.owrt-restore /tmp/.owrt-restore
    rm -f /sysupgrade.tgz "$tmp" /etc/from-archive /etc/from-tmp
    case "$scenario" in
        none|late) ;;
        truncated)
            tar czf /tmp/full.tgz -C /tmp/archive etc/from-archive
            tar cf /tmp/full.tar -C /tmp/archive etc/from-tmp
            head -c 12 /tmp/full.tgz > /sysupgrade.tgz
            head -c 12 /tmp/full.tar > "$tmp"
            ;;
        tmp-good) tar cf "$tmp" -C /tmp/archive etc/from-tmp ;;
        tmp-only|vanished) echo invalid > "$tmp" ;;
        *)
            extra1='' extra2=''
            [ "$scenario" != mixed-tgz ] || extra1=etc/collision
            [ "$scenario" != mixed-tmp ] || extra2=etc/collision
            tar czf /sysupgrade.tgz -C /tmp/archive etc/from-archive $extra1
            tar cf "$tmp" -C /tmp/archive etc/from-tmp $extra2
            ;;
    esac
    if [ -e /sysupgrade.tgz ]; then
        sha256sum /sysupgrade.tgz | cut -d' ' -f1 >/etc/input
        sha256sum "$tmp" | cut -d' ' -f1 >/tmp/input
    fi
    rc=0
    do_mount_root || rc=$?
    case "$scenario" in
        none|late) ;;
        tmp-good) [ ! -e /etc/from-archive ]; [ "$(cat /etc/from-tmp)" = second ] ;;
        truncated|tmp-only|vanished) [ ! -e /etc/from-archive ]; [ ! -e /etc/from-tmp ] ;;
        *) [ "$(cat /etc/from-archive)" = original ]; [ "$(cat /etc/from-tmp)" = second ] ;;
    esac
    [ "$(cat /etc/collision/child)" = keep ]
    if [ "$fixed" = 1 ]; then
        case "$scenario" in
            truncated|tmp-only|vanished|mixed-*) [ "$rc" != 0 ] ;;
            *) [ "$rc" = 0 ] ;;
        esac
    fi
    case "$scenario" in
        replace)
            original=/sysupgrade.tgz
            [ "$fixed" = 0 ] || original=$saved
            cp "$original" /copy
            mv /copy "$original"
            ;;
        edit) echo edited >> "$tmp" ;;
        late) echo late > /sysupgrade.tgz ;;
        vanished) rm "$tmp" ;;
        missing-receipt) rm -f /tmp/.owrt-restore/mounts ;;
        unready)
            # A nominally successful done must not vouch for a pending overlay.
            ln -sfn 1 /overlay/.fs_state
            mkdir -p /tmp/noop
            printf '#!/bin/sh\nexit 0\n' >/tmp/noop/mount_root
            chmod 755 /tmp/noop/mount_root
            ;;
    esac
    case "$fixed:$scenario" in
        0:*|1:none|1:both|1:tmp-good) expected=ok ;;
        *) expected=fail ;;
    esac
    if [ "$scenario" = done-fail ]; then
        PATH=/tmp/reject:$PATH finish "$expected"
        [ -f /tmp/done-failed ]
    elif [ "$scenario" = unready ]; then
        PATH=/tmp/noop:$PATH finish "$expected"
        [ "$(readlink /overlay/.fs_state)" = 1 ]
        /sbin/mount_root "done"
        [ "$(readlink /overlay/.fs_state)" = 2 ]
    else
        finish "$expected"
    fi
    if [ "$fixed" = 0 ]; then
        [ ! -e /sysupgrade.tgz ]
        [ ! -e "$tmp" ]
    else
        case "$scenario" in
            late) [ "$(cat /sysupgrade.tgz)" = late ] ;;
            mixed-tgz|replace) check_archive "$saved" /etc/input; [ ! -e "$tmp" ] ;;
            mixed-tmp) [ ! -e /.owrt-restore ]; check_archive "$tmp" /tmp/input ;;
            edit) [ ! -e "$saved" ]; [ "$(tail -c 7 "$tmp")" = edited ] ;;
            tmp-only) [ "$(cat "$tmp")" = invalid ]; [ ! -e /.owrt-restore ] ;;
            vanished) [ ! -e /.owrt-restore ] ;;
            done-fail|truncated|unready|missing-receipt) check_archive "$saved" /etc/input; check_archive "$tmp" /tmp/input ;;
            none|both|tmp-good) [ ! -e /.owrt-restore ]; [ ! -e "$tmp" ]; [ ! -e /sysupgrade.tgz ] ;;
        esac
    fi
    echo "FS:restore:$scenario:preinit=$rc:S95=$result"
done
echo edited > /etc/from-archive
halt
