#!/bin/sh
# A separate control with network.interface notifications, no CLI dumps.
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
[ "$$" = 2 ] && [ "$(ls /sys/class/net)" = lo ] && [ -p /proc/kmsg ] || exit 125
[ ! -e /dev/watchdog ] && [ ! -e /dev/log ] && [ ! -e /var/run/ubus/ubus.sock ] || exit 125
[ -z "$(ls -A /etc/config)" ] && [ "$1" = bus ] || exit 125
ip link set lo up
mkdir -p /tmp/resolv.conf.d /tmp/hosts
touch /etc/config/dhcp
if [ "${POOL:-0}" = 1 ]; then
    printf "config dhcp 'trial'\n option interface trial\n option dhcpv6 server\n" >/etc/config/dhcp
fi
printf "config interface 'trial'\n option device lo\n option proto none\n" >/etc/config/network
case "$2" in
    V) bus=/sbin/ubusd; network=/sbin/netifd; dhcp=/usr/sbin/odhcpd;;
    M) bus=/tmp/test/ubusd-rs; network=/tmp/test/netifd-rs; dhcp=/tmp/test/odhcpd-rs;;
    *) exit 2;;
esac
"$bus" & b=$!
sleep 1
"$network" -S & n=$!
if [ "${SUB:-1}" = 1 ]; then "$dhcp" -f & d=$!; fi
sleep 2
for step in 0 1 2 3 4; do
    if [ "$step" -gt 0 ]; then
        kill "$b"; wait "$b" || :
        "$bus" & b=$!
        sleep 6
    fi
    echo step "$step"
    sha256sum /proc/$b/exe /proc/$n/exe
    if [ -n "${d:-}" ]; then
        sha256sum /proc/$d/exe
        ubus -t 2 call dhcp ipv6leases >/dev/null
    fi
    ubus monitor >/tmp/check 2>&1 & viewer=$!
    sleep 1
    for action in down up; do
        ubus -t 2 call network.interface.trial "$action"
        sleep 1
        echo state "$action" "$(ubus -t 2 call network.interface.trial status | jsonfilter -e '@.up')"
    done
    kill "$viewer"; wait "$viewer" || :
    cat /tmp/check
done
