#!/bin/sh
# PID 1 of a dedicated disposable virtual guest only. Not a host test.
[ "$$" = 1 ] && [ -f /owrt-guest-fstools ] || exit 125
set -e
export PATH=/bin:/sbin
mode="$1"
grep -q "lab=$mode" /proc/cmdline || exit 125
grep -q ' / squashfs ro' /proc/mounts || exit 125
case "$mode" in
    gpt-*) [ "$(cat /sys/class/block/vda/size)" = 393216 ] || exit 125;;
    *) [ "$(cat /sys/class/block/vda/size)" = 131072 ] || exit 125;;
esac
phase="$2"
echo "FS:phase:$mode:$phase"
trap 'echo FS:failed; poweroff -f' EXIT

fail() { echo "FS:FAIL:$1"; exit 1; }
no() {
    if "$@"; then fail "unexpected success: $*"; else [ "$?" = 255 ] || fail "status: $*"; fi
}
halt() { trap - EXIT; sync; echo "FS:ok:$mode"; poweroff -f; }
stage() { mount -t ubifs /dev/ubi0_1 /stage; }
unstage() { sync; umount /stage; }

persistent() {
    grep -q '^/dev/ubi0_1 /overlay ubifs rw,noatime' /proc/mounts || fail data
    grep -q '^overlayfs:/overlay / overlay rw,noatime' /proc/mounts || fail overlay
    grep -q '^/dev/ubiblock0_0 /rom squashfs ro' /proc/mounts || fail rom
    [ "$(cat /rom/etc/rom-proof)" = stock ] || fail lower
    [ ! -e /rom/etc/test ] || fail immutable
    for p in proc sys dev tmp; do grep -q " /$p " /proc/mounts || fail "missing $p"; done
    echo FS:persistent
}
temporary() {
    grep -q '^overlayfs:/tmp/root / overlay rw,noatime' /proc/mounts || fail not-ram
    [ ! -L /overlay/.fs_state ] || fail false-ready
    echo ram-only > /etc/volatile
    [ "$(cat /tmp/root/upper/etc/volatile)" = ram-only ] || fail wrong-ram
    echo FS:temporary
}
boot() {
    PREINIT=1 /sbin/mount_root start ""
}
finish() {
    /sbin/mount_root done
    [ "$(readlink /overlay/.fs_state)" = 2 ] || fail ready
    echo FS:ready
}
data() {
    [ "$(cat /etc/test)" = hello ] || fail persistence
    [ "$(cat /overlay/upper/etc/test)" = hello ] || fail backing
    echo FS:data
}
save() {
    echo hello > /etc/test
    mkdir -p /etc/testdir/deeper /etc/.hidden/d
    echo 1 > /etc/.hidden/d/test
    echo 2 > /etc/testdir/deeper/test
    ln -s /rom/etc /etc/testdir/link
    sync
}
gone() {
    [ ! -e /etc/test ] && [ ! -e /etc/testdir ] || fail not-cleared
    [ ! -L /overlay/.owrt-reset-v1 ] || fail repeated-reset
    if [ -e /etc/.hidden/d/test ]; then
        [ "$phase" = c ] || fail dot-directory
        echo FS:dot-retained
    else
        echo FS:dot-gone
    fi
    echo FS:cleared
}
case "$mode" in
first)
    no /sbin/mount_root stop
    SHUTDOWN=1 /sbin/mount_root stop
    no /sbin/mount_root start
    boot
    persistent
    [ "$(readlink /overlay/.fs_state)" = 1 ] || [ "$phase" = c ] || fail pending
    finish
    save
    data
    ;;
warm)
    if [ "$phase" = rust ]; then
        touch /tmp/.preinit
        /sbin/mount_root
        rm /tmp/.preinit
        boot
    else
        boot
    fi
    persistent
    data
    finish
    finish
    printf N | no /sbin/factoryreset
    printf Y | no /sbin/jffs2reset
    if [ "$phase" = rust ]; then
        no /sbin/jffs2mark -y
        no /sbin/factoryreset -yX
        mkdir /overlay/sub
        mount -t tmpfs tmpfs /overlay/sub
        no /sbin/factoryreset -y
        umount /overlay/sub
        mount -o bind /overlay/upper /stage
        no /sbin/factoryreset -y
        umount /stage
        [ ! -L /overlay/.owrt-reset-v1 ] || fail accidental-reset
    fi
    echo FS:refused
    /sbin/firstboot -y
    if [ "$phase" = rust ]; then
        [ -L /overlay/.owrt-reset-v1 ] || fail reset-record
        printf 'yz' >/tmp/confirmation
        {
            /sbin/factoryreset -y
            /sbin/factoryreset
            [ "$(cat)" = z ] || fail unexpected-stdin-consumption
        } </tmp/confirmation
        echo FS:confirmed-once
        no /sbin/factoryreset -ky
        no /sbin/mount_root done
        data
    fi
    echo FS:scheduled
    ;;
clear)
    boot
    persistent
    finish
    gone
    save
    mkdir -p /tmp/saved/etc
    echo archive > /tmp/saved/etc/recovered
    tar czf /sysupgrade.tgz -C /tmp/saved etc/recovered
    /sbin/jffs2reset -ky
    echo FS:kept
    ;;
restore)
    INITRAMFS=1
    . /lib/preinit/80_mount_root
    boot_run_hook() { :; }
    PREINIT=1
    export PREINIT
    do_mount_root
    persistent
    finish
    gone
    [ "$(cat /etc/recovered)" = archive ] || fail restore
    rm -f /sysupgrade.tgz
    save
    echo FS:restored
    ;;
ram)
    /sbin/mount_root ram
    temporary
    if [ "$phase" = rust ]; then no /sbin/mount_root done; fi
    ;;
pending)
    stage
    rm /stage/.fs_state
    unstage
    no /sbin/jffs2mark -y
    stage
    [ ! -L /stage/.owrt-reset-v1 ] || fail missing-state-request
    ln -s 1 /stage/.fs_state
    unstage
    boot
    persistent
    data
    finish
    [ ! -e /etc/volatile ] || fail retained-ram
    ;;
invalid|stale|layout|pivot)
    stage
    case "$mode" in
    invalid) rm /stage/.fs_state; ln -s 2broken /stage/.fs_state;;
    stale) ln -s owrt-reset-v1:discard-all:ubifs:/dev/ubi0_1:00000000000000000000000000000001 /stage/.owrt-reset-v1;;
    layout) mv /stage/work /stage/old; ln -s / /stage/work;;
    pivot) echo bad > /stage/upper/rom;;
    esac
    unstage
    boot
    temporary
    no /sbin/mount_root done
    stage
    [ "$(cat /stage/upper/etc/test)" = hello ] || fail silent-erase
    case "$mode" in
    invalid) rm /stage/.fs_state; ln -s 2 /stage/.fs_state;;
    stale) rm /stage/.owrt-reset-v1;;
    layout) rm /stage/work; mv /stage/old /stage/work;;
    pivot) rm /stage/upper/rom;;
    esac
    unstage
    echo FS:intact
    ;;
ext-overlay|ext-direct|ext-error|ext-empty)
    stage
    mkdir -p /stage/upper/sbin
    cat >/stage/upper/sbin/block <<'END'
#!/bin/sh
[ -f /owrt-guest-fstools ] && [ "$1" = extroot ] || exit 125
set -e
echo called >/tmp/helper-ran
case "$mode" in
ext-direct)
    base=/tmp/extroot/mnt
    mkdir -p "$base"
    mount -t tmpfs -o mode=0755 direct "$base"
    mkdir -p "$base/tmp"
    chmod 1777 "$base/tmp"
    cp -a /lib /bin "$base/"
    echo direct > "$base"/choice
    ;;
ext-overlay|ext-error)
    base=/tmp/extroot/overlay
    mkdir -p "$base"
    mount -t tmpfs -o mode=0755 external "$base"
    mkdir "$base"/upper
    echo external > "$base"/upper/choice
    [ "$mode" = ext-overlay ] || exit 1
    ;;
ext-empty) exit 0;;
*) exit 125;;
esac
END
    chmod 755 /stage/upper/sbin/block
    unstage
    export mode
    boot
    [ "$(cat /tmp/helper-ran)" = called ] || fail no-helper
    if grep -q '^.* /tmp/overlay ' /proc/mounts; then fail staged-leak; fi
    case "$mode" in
    ext-direct)
        grep -q '^direct / tmpfs rw' /proc/mounts || fail direct
        [ "$(cat /choice)" = direct ] || fail wrong-root
        grep -q '^/dev/ubiblock0_0 /rom squashfs ro' /proc/mounts || fail direct-rom
        ;;
    ext-overlay)
        grep -q '^external /overlay tmpfs rw' /proc/mounts || fail external
        [ "$(cat /choice)" = external ] || fail wrong-upper
        no /sbin/mount_root done
        no /sbin/factoryreset -y
        [ ! -L /overlay/.owrt-reset-v1 ] || fail wrong-request
        ;;
    ext-empty|ext-error)
        persistent
        data
        [ ! -e /choice ] || fail false-external
        rm /sbin/block
        ;;
    esac
    echo FS:external-checked
    ;;
readonly)
    boot
    persistent
    data
    mount -o remount,bind,ro /overlay /overlay
    grep -q '^/dev/ubi0_1 /overlay ubifs ro' /proc/mounts || fail readonly
    no /sbin/factoryreset -y
    no /sbin/mount_root done
    [ ! -L /overlay/.owrt-reset-v1 ] || fail read-only-request
    data
    ;;
archive)
    boot
    persistent
    echo first > /sysupgrade.tgz
    echo second > /overlay/sysupgrade.tgz
    no /sbin/factoryreset -ky
    [ ! -L /overlay/.owrt-reset-v1 ] || fail conflict-request
    [ "$(cat /sysupgrade.tgz)" = first ] || fail lost-upper
    [ "$(cat /overlay/sysupgrade.tgz)" = second ] || fail lost-root
    rm /sysupgrade.tgz /overlay/sysupgrade.tgz
    echo FS:conflict-preserved
    ;;
missing)
    /sbin/ubirename /dev/ubi0 rootfs_data saved-data
    boot
    temporary
    no /sbin/mount_root done
    no /sbin/jffs2mark -y
    /sbin/ubirename /dev/ubi0 saved-data rootfs_data
    stage
    [ "$(cat /stage/upper/etc/test)" = hello ] || fail missing-data
    unstage
    ;;
malformed|mapped|bad-mount)
    # This entire job uses a one-off copy of the disposable guest volume.
    case "$mode" in
    malformed) echo INVALID > /tmp/fixture;;
    mapped)
        dd if=/dev/zero bs=1 count=256 | /bin/busybox tr '\000' '\377' > /tmp/fixture
        echo nonempty >> /tmp/fixture
        ;;
    bad-mount)
        dd if=/dev/ubi0_1 bs=124 count=1 of=/tmp/fixture
        echo incomplete >> /tmp/fixture
        ;;
    esac
    /sbin/ubiupdatevol /dev/ubi0_1 /tmp/fixture
    boot
    temporary
    no /sbin/mount_root done
    no /sbin/factoryreset -y
    dd if=/dev/ubi0_1 bs=1 count="$(wc -c </tmp/fixture)" of=/tmp/after
    /bin/busybox cmp /tmp/fixture /tmp/after
    echo FS:content-intact
    ;;
depth)
    stage
    dir=/stage
    i=0
    while [ "$i" -lt 97 ]; do
        dir="$dir/d"
        mkdir "$dir"
        i=$((i + 1))
    done
    echo last > "$dir/file"
    unstage
    /sbin/jffs2mark -y
    boot
    temporary
    stage
    [ -L /stage/.owrt-reset-v1 ] || fail lost-intent
    [ "$(cat /stage/upper/etc/test)" = hello ] || fail early-delete
    [ "$(cat "$dir/file")" = last ] || fail partial-delete
    unstage
    echo FS:limit-refused
    ;;
replacement)
    /sbin/jffs2mark -y
    stage
    request="$(readlink /stage/.owrt-reset-v1)"
    unstage
    /sbin/ubiupdatevol /dev/ubi0_1 -t
    stage
    echo survivor >/stage/keep
    ln -s "$request" /stage/.owrt-reset-v1
    unstage
    boot
    temporary
    no /sbin/mount_root done
    stage
    [ "$(cat /stage/keep)" = survivor ] || fail replaced-data
    [ "$(readlink /stage/.owrt-reset-v1)" = "$request" ] || fail stale-request
    unstage
    echo FS:new-uuid-survived
    ;;
reboot)
    boot
    persistent
    data
    echo FS:reboot-request
    /sbin/jffs2reset -yr
    fail reboot-returned
    ;;
rebooted)
    boot
    persistent
    gone
    finish
    save
    ;;
seed-boot)
    stage
    [ "$(cat /stage/upper/etc/test)" = hello ] || fail missing-test
    rm /stage/.fs_state
    unstage
    ;;
seed-reset)
    boot
    persistent
    data
    echo vault > /sysupgrade.tgz
    sync
    /sbin/factoryreset -ky
    [ -L /overlay/.owrt-reset-v1 ] || fail missing-authorization
    ;;
cut-*)
    for arg in $(cat /proc/cmdline); do
        case "$arg" in point=*) LAB_POINT="$(echo "$arg" | cut -d= -f2)";; esac
    done
    [ -n "$LAB_POINT" ] || fail no-point
    export LAB_POINT
    case "$mode" in
    cut-boot|cut-reset) PREINIT=1 /cut/mount_root start;;
    cut-publish) boot; persistent; data; /cut/factoryreset -y;;
    cut-finish) boot; persistent; data; /cut/mount_root done;;
    esac
    fail missed-injection
    ;;
recover-boot|recover-finish)
    boot
    persistent
    data
    finish
    [ ! -L /overlay/.owrt-ready-next ] || fail ready-debris
    ;;
recover-reset)
    boot
    persistent
    gone
    [ "$(cat /sysupgrade.tgz)" = vault ] || fail lost-upgrade
    finish
    ;;
recover-published|recover-committed)
    boot
    persistent
    if [ "$mode" = recover-published ] && [ -f /etc/test ]; then
        data
        [ -d /etc/testdir/deeper ] || fail unexpected-loss
        [ -f /etc/.hidden/d/test ] || fail unexpected-dot-loss
        echo FS:undurable-request-absent
    else
        gone
    fi
    finish
    ;;
provision) : ;;
cost-*|meter-*)
    if [ "$phase" = c ]; then base=/C; else base=/R; fi
    case "$mode" in
    meter-*) base=/meter$base;;
    esac
    cost() {
        key="$1"; count="$2"; expected="$3"; shift 3
        case "$mode" in
        meter-*)
            echo "FS:meter:$key"
            rc=0
            "$@" </dev/null >/dev/null || rc=$?
            [ "$rc" = "$expected" ] || fail instrumented-status
            ;;
        *)
            /measure "$key" "$count" "$expected" "$@"
            ;;
        esac
    }
    PREINIT=1
    export PREINIT
    case "$mode" in
    *-first)
        cost first 1 0 "$base/mount_root" start ""
        persistent
        cost finish 1 0 "$base/mount_root" done
        [ "$(readlink /overlay/.fs_state)" = 2 ] || fail not-ready
        ;;
    *-warm)
        cost warm 1 0 "$base/mount_root" start ""
        persistent
        data
        cost done 8 0 "$base/mount_root" done
        [ "$(readlink /overlay/.fs_state)" = 2 ] || fail not-ready
        cost decline 8 255 "$base/factoryreset"
        if [ "$mode" = cost-warm ]; then
            cost twice 16 255 "$base/factoryreset"
        fi
        data
        cost reset 1 0 "$base/factoryreset" -y
        if [ "$phase" = rust ]; then
            [ -L /overlay/.owrt-reset-v1 ] || fail missing-native-request
        fi
        ;;
    *-next)
        cost after 1 0 "$base/mount_root" start ""
        persistent
        gone
        cost final 1 0 "$base/mount_root" done
        [ "$(readlink /overlay/.fs_state)" = 2 ] || fail not-ready
        ;;
    esac
    ;;
mtd-blank)
    before=$(sha256sum /dev/mtd1)
    boot
    temporary
    no /sbin/mount_root done
    [ "$before" = "$(sha256sum /dev/mtd1)" ] || fail changed-mtd
    echo FS:blank-refused
    ;;
gpt-blank)
    dd if=/dev/vda2 bs=4096 count=1 of=/tmp/before
    boot
    temporary
    no /sbin/mount_root done
    dd if=/dev/vda2 bs=4096 count=1 of=/tmp/after
    /bin/busybox cmp /tmp/before /tmp/after
    echo FS:blank-refused
    ;;
gpt-first|gpt-warm|gpt-reset)
    boot
    grep -q '^/dev/vda2 /overlay f2fs rw' /proc/mounts || fail f2fs
    grep -q '^/dev/vda1 /rom squashfs ro' /proc/mounts || fail lower
    grep -q '^overlayfs:/overlay / overlay rw,noatime' /proc/mounts || fail combined
    finish
    case "$mode" in
        gpt-first) save; data;;
        gpt-warm) data; /sbin/factoryreset -y; data;;
        gpt-reset) gone;;
    esac
    ;;
tail-driver)
    # Omit the checksum module for one boot. Mount failure must not
    # create a new ext4, leak a loop slot or erase the previous boot.
    boot
    temporary
    no /sbin/mount_root done
    [ ! -e /sys/class/block/loop0/loop/backing_file ] || fail stale-loop
    ;;
mtd-*|tail-*)
    boot
    grep -q '^overlayfs:/overlay / overlay rw,noatime' /proc/mounts || fail not-overlay
    case "$mode" in
    mtd-*)
        grep -q '^/dev/mtdblock1 /overlay jffs2 rw' /proc/mounts || fail mtd
        [ "$(cat /etc/mtd-fixture)" = preserved ] || fail mtd-content
        ;;
    tail-*)
        grep -q '^/dev/loop. /overlay ext4 rw' /proc/mounts || fail tail
        [ "$(cat /sys/class/block/loop0/loop/backing_file)" = /dev/vda ] || fail backing
        [ "$(cat /sys/class/block/loop0/loop/autoclear)" = 1 ] || fail leak
        ;;
    esac
    finish
    case "$mode" in
    *-first) save; data;;
    mtd-warm) data; no /sbin/factoryreset -y; data;;
    tail-warm) data; /sbin/factoryreset -y; data;;
    tail-reset) gone;;
    esac
    ;;
space)
    boot
    persistent
    finish
    save
    if dd if=/dev/urandom of=/overlay/fill bs=65536 count=256; then fail no-exhaustion; fi
    # Exhaust remaining small metadata allocations. This test never acts
    # outside the dedicated 6 MiB virtual UBIFS volume.
    i=0
    while [ "$i" -lt 256 ] && ln -s reserved "/overlay/fill$i"; do
        i=$((i + 1))
    done
    sync
    if /sbin/factoryreset -y; then
        [ -L /overlay/.owrt-reset-v1 ] || fail false-success
        echo FS:reserved-link
    else
        echo FS:request-failed
    fi
    data
    echo FS:full-intact
    ;;
nand)
    # Execute the shipped NAND configuration handoff, not sysupgrade or
    # its image writers. The whole target lives on our anonymous RAM disk.
    export PATH=/usr/bin:/bin:/sbin
    . /lib/upgrade/common.sh
    . /lib/upgrade/nand.sh
    mkdir -p /tmp/saved/etc
    echo saved > /tmp/saved/etc/from-nand
    tar czf /tmp/sysupgrade.tgz -C /tmp/saved etc/from-nand
    install_bin /sbin/mount_root
    /bin/busybox cmp /sbin/mount_root /tmp/root/sbin/mount_root
    SHUTDOWN=1 /tmp/root/sbin/mount_root stop
    nand_restore_config /tmp/sysupgrade.tgz
    INITRAMFS=1
    . /lib/preinit/80_mount_root
    boot_run_hook() { :; }
    PREINIT=1
    export PREINIT
    do_mount_root
    persistent
    [ "$(cat /etc/from-nand)" = saved ] || fail nand-backup
    [ -s /sysupgrade.tgz ] || fail lost-archive
    . /etc/init.d/done
    boot
    [ "$(readlink /overlay/.fs_state)" = 2 ] || fail nand-finish
    [ ! -e /sysupgrade.tgz ] || fail late-cleanup
    save
    echo FS:nand-upgrade
    ;;
rescue)
    PREINIT=1 /usr/libexec/owrt-stock/sbin/mount_root start ""
    persistent
    data
    /usr/libexec/owrt-stock/sbin/mount_root done
    printf n | no /usr/libexec/owrt-stock/sbin/factoryreset
    data
    echo FS:stock-rescue
    ;;
arm-offline)
    /sbin/jffs2mark -y
    stage
    [ -L /stage/.owrt-reset-v1 ] || fail missing-offline-request
    [ "$(cat /stage/upper/etc/test)" = hello ] || fail live-erase
    unstage
    ;;
no-overlay|no-overlay-first)
    if grep -qw overlay /proc/filesystems; then fail unexpected-driver; fi
    if [ "$mode" = no-overlay ]; then
        stage
        request="$(readlink /stage/.owrt-reset-v1)"
        unstage
        no /sbin/jffs2mark -y
    else
        dd if=/dev/ubi0_1 bs=4096 count=1 of=/tmp/original
    fi
    export PREINIT=1
    no /sbin/mount_root start
    grep -q '^/dev/ubiblock0_0 / squashfs ro' /proc/mounts
    if [ "$mode" = no-overlay ]; then
        stage
        [ "$(readlink /stage/.owrt-reset-v1)" = "$request" ] || fail missing-authorization
        [ "$(cat /stage/upper/etc/test)" = hello ] || fail cleared-while-unavailable
        unstage
        echo FS:deferred
    else
        dd if=/dev/ubi0_1 bs=4096 count=1 of=/tmp/after
        /bin/busybox cmp /tmp/original /tmp/after
        echo FS:no-superblock
    fi
    ;;
offline)
    /sbin/jffs2mark -y
    boot
    persistent
    gone
    finish
    ;;
*) fail bad-phase;;
esac
halt
