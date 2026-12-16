#!/bin/sh
# Native wireless control on the live radios. Lanes:
#   S  installed netifd, stock handler     B  DIR/netifd-base, stock handler
#   N  DIR/netifd-native and the native handler
#   wifi-live.sh DIR [ORDER]
# Rehearse every change in wifi-vm.sh first: a lane that fails takes the
# household's Wi-Fi with it.
# Each lane restarts the network (LAN, WAN and Wi-Fi drop), so start detached:
#   setsid sh wifi-live.sh DIR >DIR/live.log 2>&1 </dev/null &
# Only bind mounts are used: /sbin/netifd, /sbin/wifi and a copy of
# /etc/config/wireless. guard.sh restores them when no access point has
# been up for 40 s, when the script dies or runs too long, and reboots (which
# also restores) if that does not help. The script itself stops at the first
# lane whose access points do not come back.
# RESTARTS=1 only restarts the network in each lane and checks health.
# Generated files hold keys: they stay in DIR and only key names are printed.
D=$1 ORDER=${2:-"S N B"}
CFG=/etc/config/wireless
say() { echo "$(cut -d' ' -f1 /proc/uptime) $*"; }
ms() { awk '{printf "%d\n", $1*1000}' /proc/uptime; }
aps() { cat /sys/class/net/phy*-ap*/operstate 2>/dev/null | grep -c up; }
want() { i=$(($(ms)+${2:-60000})); while [ "$(aps)" != $1 ]; do [ $(ms) -lt $i ] || { say "TIMEOUT: access points up=$(aps), wanted $1"; return 1; }; ucode -e 'sleep(50)'; done; }
idle() { i=0; while ubus call network.wireless status | grep -q '"pending": true' && [ $i -lt 30 ]; do sleep 1; i=$((i+1)); done; }
use() { awk '/^usage/{print $2}' /sys/fs/cgroup/services/$1/cpu.stat 2>/dev/null || echo 0; }
# Everything the handler decided, for comparison between lanes.
snap() {
	o=$D/snap.$1; { for p in $(ls /sys/class/net | sed -n 's/^\(phy[0-9]*\)-ap0$/\1/p'); do
		echo "## $p"; cat /var/run/hostapd-$p.conf; for f in /var/run/hostapd-$p-ap*.*; do echo "$f $(sha256sum < $f)"; done; done
	echo "## state"; iw dev | grep -vE 'ifindex|wdev|qsz|^[	 ]+[0-9]+	'; iw reg get | head -n3
	for b in /sys/class/net/br-lan/brif/*; do echo "$b $(cat $b/isolated $b/hairpin_mode $b/multicast_to_unicast $b/state 2>/dev/null | tr '\n' ' ')"; done
	ubus call network.wireless status; } > $o 2>&1
}
compare() {
	for s in $D/snap.$1*; do v=${s##*.}; r=$D/snap.S1.$v; [ $s != $r ] && [ -e $r ] || continue
		cmp -s $r $s && echo "${s##*snap.} same ($(wc -l < $s) lines)" || { echo "${s##*snap.} DIFFERS"; grep -vxFf $r $s | sed -E 's/(pass|psk|key|ssid|addr|bssid)([^=:]*)[=: ].*/\1\2=<hidden>/' | sed 's/^/   + /' | head -n12; grep -vxFf $s $r | sed -E 's/(pass|psk|key|ssid|addr|bssid)([^=:]*)[=: ].*/\1\2=<hidden>/' | sed 's/^/   - /' | head -n12; }
	done
}
health() {
	sleep 3; say "$1 ap=$(aps) clients=$(for i in $(ls /sys/class/net | grep -- -ap); do iwinfo $i assoclist | grep -c dBm; done | tr '\n' ',') wan=$(ping -c1 -W2 1.1.1.1 2>/dev/null | grep -c ' 0% packet loss') dns=$(nslookup openwrt.org 127.0.0.1 2>/dev/null | grep -c '^Address.*[0-9]$') netifd=$(sha256sum < /proc/$(pidof netifd | tr ' ' '\n' | tail -n1)/exe | cut -c1-8) $(grep -E 'VmRSS|RssAnon|Threads' /proc/$(pidof netifd | tr ' ' '\n' | tail -n1)/status | tr -s '\t\n ' ' ')"
}
# $1 label, $2 access points expected afterwards, rest: command that may drop them
timed() {
	l=$1 expect=$2; shift 2; c=$(use network) w=$(use wpad) a=$(ms); "$@" >/dev/null 2>&1; b=$(ms)
	want 0 1500 >/dev/null; want $expect; e=$(ms); idle; sleep 1; say "$l returned_ms=$((b-a)) up_ms=$((e-a)) network_us=$(($(use network)-c)) wpad_us=$(($(use wpad)-w))"
}
quiet() { l=$1; shift; c=$(use network) w=$(use wpad) j=$(cat /sys/class/net/phy*-ap0/ifindex | tr '\n' ' ') a=$(ms); "$@" >/dev/null 2>&1; b=$(ms); sleep 3; say "$l returned_ms=$((b-a)) network_us=$(($(use network)-c)) wpad_us=$(($(use wpad)-w)) interfaces_kept=$([ "$j" = "$(cat /sys/class/net/phy*-ap0/ifindex | tr '\n' ' ')" ] && echo yes || echo no)"; }
variant() { # label, access points expected, uci edits
	cp $D/wireless.orig $D/uci/wireless; echo "$3" | uci -q -c $D/uci -t $D/uci.save batch; uci -c $D/uci -t $D/uci.save commit wireless; cat $D/uci/wireless > $D/wireless.live
	c=$(use network) a=$(ms); ubus call network reload; sleep 2; want $2 15000; idle; sleep 2; say "$k$n $1 ap=$(aps) network_us=$(($(use network)-c)) clients=$(for i in $(ls /sys/class/net | grep -- -ap); do iwinfo $i assoclist | grep -c dBm; done | tr '\n' ',')"; snap $k$n.$1
}
# Restoring removes the generated hostapd files: their permissions would
# otherwise outlive the lane that wrote them.
cat > $D/guard.sh <<G
aps() { cat /sys/class/net/phy*-ap*/operstate 2>/dev/null | grep -c up; }
t=0 off=0
while [ \$t -lt 1200 ] && [ \$off -lt 20 ] && kill -0 $$ 2>/dev/null && [ ! -e $D/done ]; do
	sleep 2; t=\$((t+2)); [ "\$(aps)" = 0 ] && off=\$((off+1)) || off=0; done
[ -e $D/done ] && { echo fine; exit 0; }
echo "restoring at \$(cut -d' ' -f1 /proc/uptime), seconds=\$t without_ap=\$((off*2))"; kill -9 $$ 2>/dev/null
( sleep 150; echo rebooting; mkdir -p /root/trial; cp $D/*.log /root/trial/; sync; reboot; sleep 60; reboot -f ) & w=\$!
/etc/init.d/network stop; for f in /sbin/netifd /sbin/wifi $CFG; do umount -l \$f; done
rm -f /var/run/hostapd-phy*; /etc/init.d/wpad restart; /etc/init.d/network start
i=0; while [ "\$(aps)" -lt 2 ] && [ \$i -lt 100 ]; do sleep 1; i=\$((i+1)); done; sleep 5
[ "\$(aps)" -ge 2 ] && ip addr show br-lan | grep -q 'inet ' && { kill \$w; echo "restored after \$i s"; }
G
rm -rf $D/done $D/snap.* $D/uci; mkdir $D/uci; chmod 700 $D; setsid sh $D/guard.sh > $D/guard.log 2>&1 </dev/null &
sed '1s|.*|#!/sbin/netifd --wifi|' /rom/sbin/wifi > $D/wifi.native; chmod 755 $D/wifi.native $D/netifd-*
cp $CFG $D/wireless.orig; cp $CFG $D/wireless.live; mount --bind $D/wireless.live $CFG || exit 1
G1=$(head -c16 /dev/urandom | sha256sum | cut -c1-24) G2=$(head -c16 /dev/urandom | sha256sum | cut -c1-24)
guest="set wireless.guest=wifi-iface
set wireless.guest.device=radio0
set wireless.guest.network=lan
set wireless.guest.mode=ap
set wireless.guest.ssid=trial-guest
set wireless.guest.isolate=1
set wireless.guest.encryption=psk2"
logger -t trial "begin wifi"; n=0; health before
for k in $ORDER; do
	n=$((n+1)); a=$(ms); /etc/init.d/network stop; sleep 1; umount -l /sbin/netifd 2>/dev/null; umount -l /sbin/wifi 2>/dev/null; rm -f /var/run/hostapd-phy*; /etc/init.d/wpad restart
	case $k in B) mount --bind $D/netifd-base /sbin/netifd ;; N) mount --bind $D/netifd-native /sbin/netifd && mount --bind $D/wifi.native /sbin/wifi ;; esac
	b=$(ms); /etc/init.d/network start; want 2 || { say "$k$n: giving up"; logread | tail -n 200 > $D/failed.log; exit 1; }; say "$k$n network start to both access points: $(($(ms)-b))ms, cpu_us=$(use network)"; sleep 12; idle; [ -n "$RESTARTS" ] || /etc/init.d/dnsmasq restart; health $k$n; snap $k$n.plain
	[ -z "$RESTARTS" ] || continue
	for i in 1 2 3; do quiet "$k$n reload, nothing changed" ubus call network reload; done
	quiet "$k$n wifi reconf" /sbin/wifi reconf
	for i in 1 2; do timed "$k$n wifi up" 2 /sbin/wifi up; done
	if [ $n -le 2 ]; then
		variant guest 3 "$guest
set wireless.guest.key=$G1"
		variant guest-key 3 "$guest
set wireless.guest.key=$G2"
		variant guest-sae-11r 3 "$guest
set wireless.guest.key=$G2
set wireless.guest.encryption=sae-mixed
set wireless.guest.ieee80211r=1
set wireless.guest.ft_over_ds=0
set wireless.guest.hidden=1
set wireless.guest.maxassoc=7"
		variant channel 2 "set wireless.radio0.channel=1
set wireless.radio0.htmode=HT20"
		variant width 2 "set wireless.radio1.htmode=HE40
set wireless.radio1.channel=36
set wireless.radio1.txpower=15"
		variant radio0-off 1 "set wireless.radio0.disabled=1"
		variant bad-key 2 "$guest
set wireless.guest.key=short"
		variant back 2 ""
		timed "$k$n wpad restart" 2 /etc/init.d/wpad restart; health "$k$n after wpad restart"
		p=$(pidof hostapd | tr ' ' '\n' | sort -n | tail -n1); timed "$k$n hostapd killed" 2 kill -9 $p; health "$k$n after kill"; snap $k$n.end
	fi
done
compare; umount -l $CFG; cmp $CFG $D/wireless.orig && echo "config back"
[ "$k" = S ] || { /etc/init.d/network stop; umount -l /sbin/netifd; umount -l /sbin/wifi; /etc/init.d/network start; want 2; sleep 12; }
# procd stops respawning dnsmasq after too many restarts within an hour, with
# either netifd; starting the service afresh clears that count.
/etc/init.d/dnsmasq restart
health end; [ "$(aps)" = 2 ] && touch $D/done
for f in /sbin/netifd /sbin/wifi; do cmp $f /rom$f && echo "stock $f"; done; echo "mounts left: $(grep -cE '/sbin/(netifd|wifi)|config/wireless' /proc/mounts)"
echo "== log"; logread | sed -n '/trial: begin wifi/,$p' | grep -iE 'netifd.*(wireless|radio|wifi|panic)|crash|segfault|procd' | grep -vE 'udhcpc|wan' | sed -E 's/([0-9a-f]{2}:){5}[0-9a-f]{2}/<mac>/g' | cut -c1-200 | tail -n 80
