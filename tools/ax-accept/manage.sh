#!/bin/sh
# Invoked only inside benchmark/ns_exec.c on a clean release root.
set -eu
[ "${OWRT_BENCH_NAMESPACE-}" = 1 ] && [ "$$" = 2 ] || exit 125
image=$1; bundle=$2; scenario=$3; variant=$4
[ "$(awk -F: 'NR>2 {gsub(/ /,"",$1); print $1}' /proc/net/dev)" = lo ] || exit 125

root=$bundle/root
mount --bind "$image" "$root"
mount -o remount,bind,ro "$root"
for dir in tmp etc dev; do mount -t tmpfs -o size=1m,mode=0755 tmpfs "$root/$dir"; done
mount --bind /proc "$root/proc"
mount -t sysfs -o ro sysfs "$root/sys"
mkdir -p "$root/etc/config" "$root/tmp/run/ubus" "$root/tmp/test"
cp "$image/etc/passwd" "$image/etc/group" "$image/etc/protocols" "$root/etc/"
mount --bind "$bundle/bin" "$root/tmp/test"
mount -o remount,bind,ro "$root/tmp/test"
for node in null zero urandom random; do
    touch "$root/dev/$node"
    mount --bind "/dev/$node" "$root/dev/$node"
done
mkfifo "$root/dev/mock"
exec 3<>"$root/dev/mock"
mount --bind "$root/dev/mock" "$root/proc/kmsg"
case "$variant" in O|V|B|H|R|D|N|S) ;; *) exit 2;; esac
if [ "${AX_READONLY_FIXTURE:-0}" = 1 ]; then
    acl=$root/usr/share/rpcd/acl.d
    mount -t tmpfs -o size=128k,mode=0755 tmpfs "$acl"
    printf '%s\n' '{"unauthenticated":{"read":{"ubus":{"luci":["getVersion","getFeatures"]}}}}' >"$acl/fixture.json"
fi
cp "$bundle/inside.sh" "$root/tmp/inside.sh"
ip link set lo up
cd "$root"
exec chroot . /bin/sh /tmp/inside.sh "$variant" "$scenario"
