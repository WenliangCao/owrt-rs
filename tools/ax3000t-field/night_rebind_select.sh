#!/bin/sh
# Oracle. The release filesystem stays read-only, including /sbin/udhcpc.
set -eu
[ "$(uname -sm)" = 'Linux aarch64' ]
. "$HOME/.cargo/env"
cargo -V | grep -F huacnlee/cargo
here=$(dirname "$(realpath "$0")")
lab=$(realpath "$1")
image=$(realpath "$2")
shift 2
umask 077
work=$(mktemp -d)
mkdir "$work/root" "$work/bin"
cp "$lab/ns" "$work/"
cp "$here/night_rebind_link.sh" "$here/night_rebind_swap.sh" "$work/"
for exe in events udhcpc-rs ubusd-rs; do cp "$lab/bin/$exe" "$work/bin/"; done
sed '/^    mkdir "\$root\/tmp\/proto"/,$d' "$here/night_lab.sh" >"$work/lab.sh"
cat >>"$work/lab.sh" <<'LAB'
    [ "$scenario" = lease ] || exit 125
    for dir in sbin usr/sbin lib/apk/packages; do
        mount -t tmpfs -o size=16m,mode=0755 tmpfs "$root/$dir"
        cp -a "$image/$dir/." "$root/$dir/"
    done
    cp "$bundle/bin/udhcpc-rs" "$root/usr/sbin/"
    if [ "${STOCK_NETIFD:-0}" = 0 ]; then
        mount --bind "$bundle/bin/events" "$root/sbin/netifd"
    fi
    if [ "$variant" = E ]; then
        for script in dhcp.script dhcpv6.script; do
            sed '1c\#!/sbin/netifd --wan-event' "$image/lib/netifd/$script" >"$root/tmp/$script"
            chmod 755 "$root/tmp/$script"
            mount --bind "$root/tmp/$script" "$root/lib/netifd/$script"
        done
    fi
fi
cp "$bundle/inside.sh" "$root/tmp/inside.sh"
unshare -n sh -c 'touch "$1/tmp/ready"; exec sleep 84' sh "$root" & other=$!
sleep 1
[ -f "$root/tmp/ready" ] && [ "$(nsenter -t "$other" -n ip -o link show | wc -l)" -eq 1 ] || exit 125
if [ "${REPLACE:-0}" = 1 ]; then
    . ./night_rebind_link.sh
    cp night_rebind_swap.sh "$root/tmp/swap.sh"
else
    ip link add trial0 type veth peer name srv netns "$other"
fi
nsenter -t "$other" -n ip link set lo up
nsenter -t "$other" -n ip addr add 192.0.2.1/24 dev srv
nsenter -t "$other" -n ip link set srv up
nsenter -t "$other" -n chroot "$root" /usr/sbin/dnsmasq -k --conf-file=/dev/null --user= --group= \
    --interface=srv --bind-interfaces --pid-file= --log-facility=/tmp/up --no-hosts --no-resolv \
    --dhcp-leasefile=/tmp/leases --dhcp-authoritative --dhcp-range=192.0.2.10,192.0.2.10,120s \
    --no-ping --address=/night.test/192.0.2.1 & peer=$!
sleep 1
kill -0 "$peer"
sha256sum /proc/$peer/exe
cd "$root"
exec chroot . /bin/sh /tmp/inside.sh "$scenario" "$variant"
LAB
sed '/^if \[ "\$1" = reload /,$d' "$here/night_inside.sh" >"$work/inside.sh"
cat >>"$work/inside.sh" <<'INSIDE'
[ "$1" = lease ] && [ "${OWRT_BENCH_NAMESPACE:-0}" = 1 ] || exit 125
sha256sum /lib/functions.sh /lib/netifd/proto/dhcp.sh /lib/netifd/dhcp.script /lib/netifd/dhcpv6.script
[ "$(readlink /sbin/udhcpc)" = ../bin/busybox ]
[ "$(command -v udhcpc)" = /sbin/udhcpc ]
file=/tmp/resolv.conf.d/resolv.conf.auto
mkdir -p /tmp/resolv.conf.d
cat >/etc/config/network <<'CONFIG'
config interface 'trial'
 option device 'trial0'
 option proto 'dhcp'
 option hostname '*'
CONFIG
pid=/var/run/udhcpc-trial0.pid
selector=owrt-udhcpc-use
alt=/lib/apk/packages/$selector.alternatives
change() {
    /bin/sh -ec '. /lib/functions.sh; update_alternatives "$1" "$2"' sh "$1" "$selector"
}
count() { if [ -f "$1" ]; then grep -c "$2" "$1" || :; else echo 0; fi; }
report() {
    echo status "$1" "$2" "$(count /tmp/up DHCPACK)" "$(count /tmp/up DHCPRELEASE)" \
        "$(ip -4 addr show dev trial0 | grep -c 'inet ' || :)" "$(ip -4 route | grep -c '^default' || :)" \
        "$(count "$file" '^nameserver ')" "$(wc -l </tmp/leases)"
}
ip link set trial0 up
/sbin/netifd -S & worker=$!
sleep 2
kill -0 "$worker"
sha256sum /proc/$worker/exe
for step in stock selected restored; do
    if [ "$step" != stock ] && [ "${REPLACE:-0}" = 0 ]; then ubus call network.interface.trial up; fi
    for n in 1 2 3 4 5 6 7 8; do
        if ubus call network.interface.trial status | jsonfilter -e '@.up' | grep -q true; then break; fi
        sleep 1
    done
    client=$(cat "$pid")
    kill -0 "$client"
    [ "$(awk '{print $4}' /proc/$client/stat)" = "$worker" ]
    sha256sum /proc/$client/exe
    ubus call network.interface.trial status | jsonfilter -e '@["ipv4-address"][*].address' | grep -Fxq 192.0.2.10
    ip -4 addr show dev trial0 | grep -q 'inet 192.0.2.10/24 '
    [ "$(ip -4 route show | awk '/^default/{print $3}')" = 192.0.2.1 ]
    grep -Fxq 'nameserver 192.0.2.1' "$file"
    nslookup -type=A night.test 192.0.2.1 >/tmp/answer
    awk '/^Name:/{seen=1} seen && /^Address/{print $NF}' /tmp/answer | grep -Fxq 192.0.2.1
    report "$step" up
    case "$step" in
        stock)
            printf '200:/sbin/udhcpc:/usr/sbin/udhcpc-rs\n' >"$alt"
            change install
            [ "$(readlink /sbin/udhcpc)" = /usr/sbin/udhcpc-rs ];;
        selected)
            change remove
            [ "$(readlink /sbin/udhcpc)" = /bin/busybox ]
            rm "$alt";;
        restored) [ "$(readlink /sbin/udhcpc)" = /bin/busybox ];;
    esac
    sha256sum /sbin/udhcpc /proc/$client/exe
    [ "$(cat "$pid")" = "$client" ]
    if [ "${ACTIVE_RELEASE:-0}" = 1 ]; then
        ubus call network.interface.trial renew
        sleep 2
        report "$step" renewed
        kill -USR2 "$client"
        sleep 2
        report "$step" released
        kill -0 "$client"
    fi
    if [ "${REPLACE:-0}" = 1 ] && [ "$step" != restored ]; then
        . /tmp/swap.sh
        continue
    fi
    ubus call network.interface.trial down
    sleep 2
    report "$step" down
    [ ! -e "/proc/$client" ] && [ ! -e "$pid" ] || exit 23
    if [ "$step" = selected ]; then rm /usr/sbin/udhcpc-rs; fi
done
kill -0 "$worker"
INSIDE
cd "$work"
sh -n lab.sh
sh -n inside.sh
for variant in "$@"; do
    stock=0
    active=0
    replace=0
    quick=0
    case "$variant" in
        V|E) ;;
        S) stock=1;;
        V-active|E-active) active=1;;
        S-active) stock=1; active=1;;
        V-link|E-link) replace=1;;
        S-link) stock=1; replace=1;;
        V-quick|E-quick) replace=1; quick=1;;
        S-quick) stock=1; replace=1; quick=1;;
        *) exit 2;;
    esac
    base=${variant%%-*}
    if [ "$base" = S ]; then base=V; fi
    echo selector "$variant" "$(date -u +%FT%TZ)"
    run=$(mktemp -d)
    sudo -n env QUICK="$quick" REPLACE="$replace" STOCK_NETIFD="$stock" ACTIVE_RELEASE="$active" timeout -k 2 80 strace -ff -ttt -o "$run/exec" -e trace=execve ./ns /bin/sh lab.sh "$image" "$work" lease "$base"
    sudo -n awk '/execve\("\/lib\/netifd\/dhcp.script"/ && / = 0$/ {c++}
        /execve\("\/bin\/sh"/ && /"\/lib\/netifd\/dhcp.script"/ && / = 0$/ {s++}
        /execve\("\/sbin\/udhcpc"/ && / = 0$/ {u++}
        END {print "execs",u+0,c+0,s+0}' "$run"/exec.*
    if [ "$replace" = 1 ]; then
        sudo -n awk '/execve\("\/sbin\/udhcpc"/ && / = 0$/ {starts[FILENAME]=$1}
            /\+\+\+ exited with 0/ && starts[FILENAME] {print starts[FILENAME],$1}' "$run"/exec.* | sort -n | \
            awk '{if (NR != 1 && $1 <= stop) overlap++; if ($1 >= $2) invalid++; stop=$2}
                 END {print "lifetimes",NR,overlap+0,invalid+0}'
    fi
    echo complete "$variant" "$(date -u +%FT%TZ)"
done
