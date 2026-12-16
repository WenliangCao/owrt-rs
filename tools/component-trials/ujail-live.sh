#!/bin/sh
# Let the native ujail supervise ntpd, dnsmasq, hostapd and wpa_supplicant for
# HOLD seconds, then put the stock one back. WIFI=0 leaves hostapd and
# wpa_supplicant alone. Otherwise Wi-Fi drops twice, so start it
# detached: setsid sh ujail-live.sh DIR >DIR/live.log 2>&1 </dev/null &
# guard.sh, written below, restores on its own if this script or Wi-Fi dies.
D=$1 N=$1/ujail-rs HOLD=${2:-170}
aps() { cat /sys/class/net/phy*-ap0/operstate 2>/dev/null | grep -c up; }
say() { echo "$(cut -d' ' -f1 /proc/uptime) $*"; }
restart_all() {
	/etc/init.d/sysntpd restart; /etc/init.d/dnsmasq restart
	[ "${WIFI:-1}" = 1 ] || { sleep 3; return; }
	wifi down; /etc/init.d/wpad restart; sleep 2; wifi up
	i=0; while [ "$(aps)" != 2 ] && [ $i -lt 60 ]; do sleep 1; i=$((i+1)); done; say "access points up=$(aps) after ${i}s"
}
describe() {
	for q in $(pidof ujail); do
		c=$(pgrep -P $q | head -n1); [ -n "$c" ] || continue
		n=$(cat /proc/$c/comm); [ "${WIFI:-1}" = 1 ] || case $n in ntpd|dnsmasq) ;; *) continue ;; esac
		echo "$1 $n supervisor exe=$(sha256sum < /proc/$q/exe | cut -c1-8) $(grep -E 'VmRSS|RssAnon' /proc/$q/status | tr -s '\t\n ' ' ')"
		{ grep -E '^(Uid|Gid|Groups|Cap|NoNewPrivs|Seccomp)' /proc/$c/status
		for k in cgroup ipc mnt net pid user uts; do [ "$(readlink /proc/$c/ns/$k)" = "$(readlink /proc/self/ns/$k)" ] && echo "$k shared" || echo "$k private"; done
		cat /proc/$c/limits; tr '\0' '\n' < /proc/$c/environ | grep -v '^_=' | sort
		cut -d' ' -f4-6 /proc/$c/mountinfo | grep -v ' /sbin/ujail ' | sort; } > $D/d.$1.$n
	done
}
health() {
	a=$(nslookup openwrt.org 127.0.0.1 2>/dev/null | grep -c '^Address.*[0-9]$'); b=$(nslookup openwrt.org 192.168.1.1 2>/dev/null | grep -c '^Address.*[0-9]$')
	say "$1 ap=$(aps) clients=$(for i in /sys/class/net/phy*-ap0; do iwinfo ${i##*/} assoclist | grep -c dBm; done | tr '\n' ',') dns=$a,$b leases=$(wc -l < /tmp/dhcp.leases) jails=$(pidof ujail | wc -w) hostapd=$(ubus list 'hostapd.*' | wc -l) avail=$(awk '/MemAvail/{print $2}' /proc/meminfo)"
}
cat > $D/guard.sh <<G
i=0; while [ ! -e $D/done ] && [ \$i -lt $((HOLD+200)) ]; do sleep 1; i=\$((i+1)); done
[ -e $D/done ] && [ "\$(cat /sys/class/net/phy*-ap0/operstate | grep -c up)" = 2 ] && { echo fine; exit 0; }
echo restoring; umount -l /sbin/ujail; /etc/init.d/sysntpd restart; /etc/init.d/dnsmasq restart; wifi down; /etc/init.d/wpad restart; sleep 2; wifi up; sleep 60
[ "\$(cat /sys/class/net/phy*-ap0/operstate | grep -c up)" = 2 ] || { echo rebooting; mkdir -p /root/trial; cp $D/*.log /root/trial/; sync; reboot; }
G
rm -f $D/done; setsid sh $D/guard.sh > $D/guard.log 2>&1 </dev/null &
sleep 3; logger -t trial begin; describe C; health C
mount --bind $N /sbin/ujail || exit 1
say "switch to native"; restart_all; sleep 15; describe R
t=0; while [ $t -lt $HOLD ]; do health R; sleep 20; t=$((t+20)); done
p=$(pidof ntpd | tr ' ' '\n' | sort -n | tail -n1); kill -9 $p; sleep 8; say "R ntpd killed with KILL, respawned: $(pidof ntpd)"
/etc/init.d/sysntpd stop; sleep 2; say "R after stop: ntpd=$(pidof ntpd) jails=$(pidof ujail | wc -w)"; /etc/init.d/sysntpd start
describe E
umount -l /sbin/ujail; say "switch to stock"; restart_all; sleep 10; describe S; health S; touch $D/done
names="ntpd dnsmasq"; [ "${WIFI:-1}" = 1 ] && names="$names hostapd wpa_supplicant"
for n in $names; do for k in R S; do cmp -s $D/d.C.$n $D/d.$k.$n && echo "$n C=$k same ($(wc -l < $D/d.$k.$n) lines)" || { echo "$n C/$k DIFF"; grep -vxFf $D/d.$k.$n $D/d.C.$n | sed 's/^/    C: /'; grep -vxFf $D/d.C.$n $D/d.$k.$n | sed "s/^/    $k: /"; }; done; done
cmp /sbin/ujail /rom/sbin/ujail && echo "stock file back"; for q in $(pidof ujail); do sha256sum < /proc/$q/exe | cut -c1-8; done | sort | uniq -c
echo "== log since the switch"; logread | sed -n '/trial: begin/,$p' | grep -iE 'jail|ntpd|dnsmasq|hostapd|wpa_supp|procd|netifd: Wireless|crash|segfault' | grep -vE 'AP-STA|DHCP|IEEE|WPA: |EAPOL|sta_' | cut -c1-200 | tail -60
