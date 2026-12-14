#!/bin/sh
# Oracle only. Copied as inside.sh in a private night_lab.sh bundle.
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
[ "$$" = 2 ] && [ "$(ls /sys/class/net)" = lo ] && [ -p /proc/kmsg ] || exit 125
[ ! -e /dev/watchdog ] && [ ! -e /dev/log ] && [ ! -e /var/run/ubus/ubus.sock ] || exit 125
[ -z "$(ls -A /etc/config)" ] && [ "$1" = bus ] || exit 125
ls -ld /tmp/run /tmp/run/ubus
ip link set lo up
mkdir -p /tmp/resolv.conf.d /tmp/hosts
touch /etc/config/network /etc/config/dhcp /etc/config/rpcd
case "$2" in
    V) bus=/sbin/ubusd; network=/sbin/netifd; dhcp=/usr/sbin/odhcpd; rpc=/sbin/rpcd; log=/sbin/logd;;
    M) bus=/tmp/test/ubusd-rs; network=/tmp/test/netifd-rs; dhcp=/tmp/test/odhcpd-rs; rpc=/tmp/test/rpcd-rs; log=/tmp/test/logd-rs;;
    *) exit 2;;
esac
count=${CYCLES:-32}
[ "$count" -le 32 ] && [ "$count" -ge 1 ] || exit 2
"$bus" & b=$!
sleep 1
"$network" -S & n=$!
if [ "${STDERR:-0}" = 1 ]; then "$dhcp" -f & d=$!; else "$dhcp" & d=$!; fi
"$rpc" & r=$!
"$log" -S 16 & l=$!
sleep 2
step=-2
while [ "$step" -le "$count" ]; do
    echo step "$step" "$(cut -d' ' -f1 /proc/uptime)"
    if [ "$step" -gt 0 ]; then
        kill "$b"; wait "$b" || :
        if [ $((step % 8)) = 0 ]; then sleep 2; fi
        "$bus" & b=$!
    fi
    if [ "$step" -gt -2 ]; then sleep 6; fi
    ubus -t 2 list >/tmp/objects
    sort /tmp/objects >/tmp/list
    if [ "$step" = -2 ]; then cp /tmp/list /tmp/before; cat /tmp/list; fi
    if ! cmp /tmp/list /tmp/before; then
        echo early-mismatch; cat /tmp/list
        sleep 2
        ubus -t 2 list >/tmp/objects; sort /tmp/objects >/tmp/list
        if ! cmp /tmp/list /tmp/before; then echo late-mismatch; cat /tmp/list; fi
    fi
    echo objects "$(sha256sum /tmp/list | cut -d' ' -f1)" "$(wc -l </tmp/list)"
    for p in "$n" "$d" "$r" "$l" "$b"; do
        echo proc "$p" "$(sha256sum /proc/$p/exe | cut -d' ' -f1)" "$(ls /proc/$p/fd | wc -l)" "$(awk '/RssAnon:/ {print $2}' /proc/$p/status)"
    done
    if [ "$step" -le 2 ]; then ls -l /proc/$d/fd; fi
    net_rc=0; dhcp_rc=0; uci_rc=0; log_rc=0
    ubus -t 2 call network.interface dump >/dev/null || net_rc=$?
    ubus -t 2 call dhcp ipv6leases >/dev/null || dhcp_rc=$?
    ubus -t 2 call uci configs >/dev/null || uci_rc=$?
    logger -t night "delivered-$step"
    logread -l 1 | grep -q "delivered-$step" || log_rc=$?
    echo status "$net_rc" "$dhcp_rc" "$uci_rc" "$log_rc"
    echo delivered "$step" "$(cut -d' ' -f1 /proc/uptime)"
    step=$((step+1))
done
