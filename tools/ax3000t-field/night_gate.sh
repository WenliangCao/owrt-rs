#!/bin/sh
# Read-only pre/post check. Keep raw output private for equality checks.
set -eu
[ "${1-}" = --approved ] || exit 2
cd /
cat /proc/sys/kernel/random/boot_id
sha256sum /etc/config/* | sha256sum
mount | sha256sum
[ "$(cat /tmp/sysinfo/board_name)" = xiaomi,mi-router-ax3000t ]
[ "$(uname -r)" = 6.12.112 ]
[ "$(uci get network.wan6.ra_holdoff)" = 60 ]
[ -z "$(uci changes)" ]
[ "$(awk '/MemAvailable:/{print $2}' /proc/meminfo)" -ge 71680 ]
[ "$(df -k /tmp | awk 'END{print $4}')" -ge 40960 ]
[ "$(cat /sys/class/thermal/thermal_zone0/temp)" -lt 80000 ]
[ "$(dmesg | grep -Ec 'WARNING:|Oops: |Kernel panic|BUG:|Call trace:' || :)" = 0 ]
for m in rust stock; do sha256sum -c /usr/share/owrt-control-plane/$m.sha256 >/dev/null; done
for f in /rom/bin/busybox /rom/sbin/netifd /rom/lib/netifd/dhcp.script /rom/lib/netifd/dhcpv6.script; do cmp "$f" "${f#/rom}"; done
for f in /usr/sbin/chroot /usr/bin/setsid; do [ -x "$f" ]; done
for c in procd ubusd netifd odhcpd dnsmasq logd uhttpd rpcd udhcpc odhcp6c hostapd; do
    ids=$(pidof "$c")
    for i in $ids; do echo "$c" "$(sha256sum /proc/$i/exe | cut -d' ' -f1)"; done
done
cat /proc/uptime /proc/buddyinfo
grep -E '^(MemAvailable|Slab|SUnreclaim|Cached|Shmem):' /proc/meminfo
cat /sys/class/thermal/thermal_zone0/temp
ls /sys/class/net/br-lan/brif | wc -l
iw dev | awk '/Interface/{print $2}' | while read -r dev; do iw dev "$dev" station dump | grep -c '^Station' || :; done
ip -4 route | wc -l
ip -6 route | wc -l
ubus list | wc -l
cat /proc/net/nf_conntrack 2>/dev/null | awk '/HW_OFFLOAD/{n++} /OFFLOAD/{m++}END{print "flows",NR,n+0,m+0}'
for f in /sys/kernel/debug/ppe*/bind; do if [ -r "$f" ]; then wc -l <"$f"; fi; done
for d in /tmp/axnight-*; do [ ! -e "$d" ] || exit 1; done
echo healthy
