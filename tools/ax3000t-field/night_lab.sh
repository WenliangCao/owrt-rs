#!/bin/sh
# Invoked only inside benchmark/ns_exec.c on a clean release root.
set -eu
[ "${OWRT_BENCH_NAMESPACE-}" = 1 ] && [ "$$" = 2 ] || exit 125
image=$1; bundle=$2; scenario=$3; variant=$4
case "$scenario" in lease6|lease|dual|names|check|expiry|reload|web|client|pair|chain|s4|meter|bus|log|wan|dns|uci|net) ;; *) exit 2;; esac
case "$variant" in V|M|T|E|H|A|B) ;; *) exit 2;; esac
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
if [ "$scenario" = lease6 ] || [ "$scenario" = lease ] || [ "$scenario" = dual ] || [ "$scenario" = pair ] || [ "$scenario" = wan ] || [ "$scenario" = chain ]; then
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
    if [ "$variant" = B ] || [ "$variant" = E ] || [ "$variant" = T ]; then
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
if [ "$scenario" = lease6 ] || [ "$scenario" = lease ]; then
    ip link add trial0 type veth peer name trial1
    unshare -n sh -c 'touch "$1/tmp/ready"; sleep 86' sh "$root" & other=$!
    sleep 1
    test -e "$root/tmp/ready"
    ip link set trial1 netns "$other"
    nsenter -t "$other" -n ip link set lo up
    nsenter -t "$other" -n ip link set trial1 up
    if [ "$scenario" = lease6 ]; then
        nsenter -t "$other" -n ip -6 addr add 2001:db8:1::1/64 dev trial1
        mkdir -p "$root/tmp/hosts" "$root/tmp/pio"
        cat >"$root/tmp/dhcp" <<'SERVER'
config odhcpd 'odhcpd'
 option leasefile '/tmp/leases'
 option hostsdir '/tmp/hosts'
 option piodir '/tmp/pio'
config dhcp 'trial1'
 option interface 'trial1'
 option ra 'server'
 option dhcpv6 'server'
 option ra_slaac '1'
 option ra_default '2'
 list ra_flags 'managed-config'
 list ra_flags 'other-config'
SERVER
        sleep 2
        nsenter -t "$other" -n chroot "$root" /usr/sbin/odhcpd -u -f -c /tmp & peer=$!
    else
        nsenter -t "$other" -n ip addr add 192.0.2.1/24 dev trial1
        nsenter -t "$other" -n chroot "$root" /usr/sbin/dnsmasq -k --conf-file=/dev/null --user= --group= --interface=trial1 --bind-interfaces --pid-file= --log-facility=/tmp/up --no-hosts --no-resolv --dhcp-leasefile=/tmp/testleases --dhcp-range=192.0.2.10,192.0.2.11,60s --dhcp-authoritative --no-ping --address=/night.test/192.0.2.1 & peer=$!
    fi
    sleep 1
    sha256sum /proc/$peer/exe
fi
cd "$root"
exec chroot . /bin/sh /tmp/inside.sh "$scenario" "$variant"
