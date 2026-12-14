#!/bin/sh
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
[ "$$" = 2 ] && [ "$(ls /sys/class/net)" = "$(printf 'lo\ntrial0')" ] && [ -p /proc/kmsg ] || exit 125
[ ! -e /dev/watchdog ] && [ ! -e /dev/log ] && [ ! -e /var/run/ubus/ubus.sock ] || exit 125
[ -z "$(ls -A /etc/config)" ] && [ "$1" = lease ] || exit 125
ip link set lo up
ip link set trial0 up
printf "config interface 'trial'\n option device trial0\n option proto night\n" >/etc/config/network
mkdir -p /tmp/resolv.conf.d
/tmp/test/ubusd-rs & bus=$!
sleep 1
/sbin/netifd -S & worker=$!
sleep 2
sha256sum /proc/$bus/exe /proc/$worker/exe /lib/netifd/dhcp.script
INTERFACE=trial /sbin/udhcpc -i trial0 -f -t 2 -T 2 -n -s /lib/netifd/dhcp.script -x hostname:cycle & client=$!
for phase in first hup renewed; do
    case "$phase" in
        first) expected=13; sleep 4;;
        hup) expected=14; echo '192.0.2.14 witness.test' >/tmp/custom; kill -HUP "$DNS_PEER"; sleep 1;;
        renewed) sleep 63;;
    esac
    sha256sum /proc/$client/exe /proc/$DNS_PEER/exe
    now=$(cut -d' ' -f1 /proc/uptime)
    address=$(awk '$4=="cycle"{print $3}' /tmp/testleases)
    [ -n "$address" ] || { echo no-lease; exit 3; }
    a=0; ptr=0; txt=0
    nslookup -type=A cycle.test 192.0.2.1 >/tmp/a && grep -Fq "$address" /tmp/a && a=1
    nslookup "$address" 192.0.2.1 >/tmp/ptr && grep -Fq cycle.test /tmp/ptr && ptr=1
    nslookup -type=A witness.test 192.0.2.1 >/tmp/w && grep -Fq "192.0.2.$expected" /tmp/w && txt=1
    echo result "$phase" "$now" "$(grep -c DHCPACK /tmp/up || :)" "$(wc -l </tmp/testleases)" "$(ip -4 addr show dev trial0 | grep -c 'inet ' || :)" "$a" "$ptr" "$txt"
    if [ "$a$ptr$txt" != 111 ]; then cat /tmp/a /tmp/ptr /tmp/w; fi
    if [ "${SHORT:-0}" = 1 ] && [ "$phase" = hup ]; then break; fi
done
kill "$client"; wait "$client" || :
