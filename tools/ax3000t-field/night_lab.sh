#!/bin/sh
# Invoked only inside benchmark/ns_exec.c on a clean release root.
set -eu
[ "${OWRT_BENCH_NAMESPACE-}" = 1 ] && [ "$$" = 2 ] || exit 125
image=$1; bundle=$2; scenario=$3; variant=$4
case "$scenario" in check|expiry|reload|web|client|pair|chain|s4|meter|bus|log|wan|dns|uci|net) ;; *) exit 2;; esac
case "$variant" in V|M|T|E|H|A) ;; *) exit 2;; esac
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
if [ "$scenario" = pair ] || [ "$scenario" = wan ] || [ "$scenario" = chain ]; then
    mkdir "$root/tmp/proto"
    cat >"$root/tmp/proto/test.sh" <<'PROTO'
#!/bin/sh
. /lib/functions.sh
. ../netifd-proto.sh
init_proto "$@"
proto_night_init_config() { :; }
proto_night_setup() { proto_init_update "$2" 1; proto_send_update "$1"; }
proto_night_teardown() { :; }
add_protocol night
PROTO
    chmod 755 "$root/tmp/proto/test.sh"
    mount --bind "$root/tmp/proto" "$root/lib/netifd/proto"
    component=events
    if [ "$scenario" = pair ]; then
        case "$variant" in V) component=before28;; M) component=after28;; *) exit 2;; esac
    fi
    mount --bind "$bundle/bin/$component" "$root/sbin/netifd"
    if [ "$variant" = E ] || [ "$variant" = T ]; then
        for script in dhcp.script dhcpv6.script; do
            sed '1c\#!/sbin/netifd --wan-event' "$image/lib/netifd/$script" >"$root/tmp/$script"
            if [ "$variant" = T ]; then
                sed '1a\
echo shell-path' "$root/tmp/$script" >"$root/tmp/instrumented"
                mv "$root/tmp/instrumented" "$root/tmp/$script"
            fi
            chmod 755 "$root/tmp/$script"
            mount --bind "$root/tmp/$script" "$root/lib/netifd/$script"
        done
    fi
fi
cp "$bundle/inside.sh" "$root/tmp/inside.sh"
cd "$root"
exec chroot . /bin/sh /tmp/inside.sh "$scenario" "$variant"
