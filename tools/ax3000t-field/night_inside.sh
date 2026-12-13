#!/bin/sh
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
[ "$$" = 2 ] && [ "$(ls /sys/class/net)" = lo ] && [ -p /proc/kmsg ] || exit 125
[ ! -e /dev/watchdog ] && [ ! -e /dev/log ] && [ ! -e /var/run/ubus/ubus.sock ] || exit 125
[ -z "$(ls -A /etc/config)" ] || exit 125
ip link set lo up
echo isolated
case "$1" in
check) echo clean; exit;;
expiry) sleep 60; exit 1;;
esac
if [ "$1" = uci ]; then
    cli=/sbin/uci
    [ "$2" = V ] || cli=/tmp/test/uci-rs
    echo "config demo 'main'" >/etc/config/night
    "$cli" set night.main.value=first
    "$cli" commit night
    "$cli" set night.main.value=later
    [ "$("$cli" get night.main.value)" = later ]
    "$cli" revert night
    [ "$("$cli" get night.main.value)" = first ]
    echo transaction-ok; exit
fi
bus=/sbin/ubusd; log=/sbin/logd
if [ "$2" != V ]; then bus=/tmp/test/ubusd-rs; log=/tmp/test/logd-rs; fi
if [ "$1" = meter ]; then bus=/sbin/ubusd; fi
"$bus" & daemon=$!
sleep 1
kill -0 "$daemon"
sha256sum /proc/$daemon/exe
if [ "$1" = meter ] || [ "$1" = bus ] || [ "$1" = log ]; then
    "$log" -S 16 & worker=$!
    sleep 1
    kill -0 "$worker"
    sha256sum /proc/$worker/exe
    ubus list | grep -x log
    i=0
    while [ "$i" -lt 128 ]; do
        i=$((i+1))
        logger -t night "row-$i-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
    done
    for n in 1 100 0; do
        logread -l "$n" | awk -F'row-' '/row-/{v=$2+0;if(n&&v!=last+1)bad++;if(!n)first=v;last=v;n++}END{print "read", n+0,first,last,bad+0}'
    done
    if [ "$1" = meter ]; then /tmp/test/meter; fi
    grep -E '^(VmHWM|RssAnon)' /proc/$worker/status
    kill "$worker"; wait "$worker" || :
    if ubus list | grep -x log; then exit 1; fi
    echo unregister-ok
fi
if [ "$1" = wan ]; then
    cat >/etc/config/network <<'CONFIG'
config interface 'trial'
 option device 'lo'
 option proto 'night'
CONFIG
    mkdir -p /tmp/resolv.conf.d
    /sbin/netifd -S & worker=$!
    sleep 2
    kill -0 "$worker"
    sha256sum /proc/$worker/exe /lib/netifd/dhcp.script /lib/netifd/dhcpv6.script
    ubus call network.interface.trial status | jsonfilter -e '@.up' | grep -x true
    export INTERFACE=trial interface=lo ip=192.0.2.10 mask=24 subnet=255.255.255.0 lease=60 dns=192.0.2.53
    observe() {
        ubus call network.interface.trial status | jsonfilter -e '@.up' -e '@["ipv4-address"][*].mask' -e '@["ipv6-address"][*].mask' -e '@["ipv6-prefix"][*].mask' | awk '{print}'
        ip addr show dev lo | awk '/inet /{n++} /inet6 /{m++}END{print "addr",n+0,m+0}'
        if [ -f /tmp/resolv.conf.d/resolv.conf.auto ]; then
            ls -i /tmp/resolv.conf.d/resolv.conf.auto
            sha256sum /tmp/resolv.conf.d/resolv.conf.auto
        fi
    }
    for event in bound renew renew renew drift fallback; do
        case "$event" in
            drift) echo altered >/tmp/resolv.conf.d/resolv.conf.auto; event=renew;;
            fallback) touch /etc/owrt-dhcp-stock; event=renew;;
        esac
        echo event4 "$event"; /lib/netifd/dhcp.script "$event"; observe
        if [ "$event" = renew ]; then dns=192.0.2.54; fi
    done
    rm /etc/owrt-dhcp-stock
    export ADDRESSES='2001:db8:1::2/64,300,600,150,250' PREFIXES='2001:db8:2::/56,300,600,150,250' RDNSS='2001:db8::53'
    for event in bound bound updated unbound; do
        echo event6 "$event"; /lib/netifd/dhcpv6.script lo "$event"; observe
    done
fi
