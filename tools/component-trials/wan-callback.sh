#!/bin/sh
# Swap both WAN callbacks between the stock shell scripts and the native
# netifd entry; the daemon and, unless NATIVE_CLIENTS=1, the clients stay.
#   wan-callback.sh DIR [HOLD] [ORDER]      (DIR holds netifd-rs [+ clients])
# Only the two script files are bind-mounted, with the first line changed to
# "#!DIR/netifd-rs --wan-event", so the running netifd is not restarted.
# An H lane is N plus a custom /etc/udhcpc.user, which must select the stock
# script and see its shell functions; the hook writes DIR/hook.log.
# Start detached, like wan-live.sh; it reuses the same guard.
G=/sys/fs/cgroup/trial
D=$1 HOLD=${2:-125} ORDER=${3:-"C N C N"}
S4=/lib/netifd/dhcp.script S6=/lib/netifd/dhcpv6.script H4=/lib/netifd/proto/dhcp.sh H6=/lib/netifd/proto/dhcpv6.sh
say() { echo "$(cut -d' ' -f1 /proc/uptime) $*"; }
ms() { awk '{printf "%d\n", $1*1000}' /proc/uptime; }
wait_for() { i=$(($(ms)+60000)); until "$@" >/dev/null 2>&1; do [ $(ms) -lt $i ] || { say "TIMEOUT: $*"; return 1; }; ucode -e 'sleep(100)'; done; }
reach() { ping -c1 -W1 1.1.1.1; }
reach6() { ping -6 -c1 -W1 2606:4700:4700::1111; }
use() { awk '/^usage/{print $2}' $G/$1/cpu.stat; }
snap() {
	{ for I in wan wan6; do ifstatus $I | jsonfilter -e '@["ipv4-address"]' -e '@["ipv6-address"]' -e '@["ipv6-prefix"]' -e '@.route' -e '@["dns-server"]' -e '@["dns-search"]' -e '@.data'; done
	ip addr show dev wan | grep inet; ip route show table all | grep -w wan; ip -6 route show table all | grep -w wan; cat /tmp/resolv.conf.d/resolv.conf.auto
	for f in hop_limit mtu; do echo "$f $(cat /proc/sys/net/ipv6/conf/wan/$f)"; done; echo "nd $(cat /proc/sys/net/ipv6/neigh/wan/base_reachable_time_ms /proc/sys/net/ipv6/neigh/wan/retrans_time_ms | tr '\n' ' ')"; } |
	sed -E 's/("(preferred|valid)": )[0-9]+/\1N/g; s/(valid_lft|preferred_lft|expires) [0-9]+(sec)?/\1 N/g' > $D/snap.cb.$1
}
# $1: cumulative CPU of one client and everything it ran.
report() { say "$1 v4_us=$(use wan) v6_us=$(use wan6) notify=$(grep -c notify_proto $D/mon.$2)"; }
cat > $D/guard.sh <<X
i=0; while [ ! -e $D/done ] && [ \$i -lt 1500 ]; do sleep 1; i=\$((i+1)); kill -0 $$ 2>/dev/null || break; done
sleep 2; [ -e $D/done ] && { echo fine; exit 0; }
echo restoring; for f in /etc/udhcpc.user $H4 $H6 $S4 $S6; do umount -l \$f; done; ifup wan; ifup wan6; sleep 60
ping -c3 1.1.1.1 >/dev/null || { echo rebooting; mkdir -p /root/trial; cp $D/*.log /root/trial/; sync; reboot; }
X
rm -f $D/done $D/mon.* $D/snap.cb.*; setsid sh $D/guard.sh > $D/guard.log 2>&1 </dev/null &
mkdir -p $G/wan $G/wan6 $D/C $D/R
for x in "wan udhcpc $H4 $S4" "wan6 odhcp6c $H6 $S6"; do set -- $x
	[ "${NATIVE_CLIENTS:-0}" = 1 ] && { cp $D/$2-rs $D/R/$2; chmod 755 $D/R/$2; b=$D/R/$2; } || { ln -sf $(readlink -f $(command -v $2)) $D/C/$2; b=$D/C/$2; }
	printf '#!/bin/sh\necho $$ > %s\nexec %s "$@"\n' $G/$1/cgroup.procs $b > $D/$2.start
	sed "/proto_run_command/s#\" $2 #\" $D/$2.start #" $3 > $D/$2.handler
	sed "1s|.*|#!$D/netifd-rs --wan-event|" $4 > $D/$2.native; chmod 755 $D/$2.start $D/$2.handler $D/$2.native
	ifdown $1; mount --bind $D/$2.handler $3 || exit 1
done
echo "echo \"\$1 \$INTERFACE \$(type proto_init_update)\" >> $D/hook.log" > $D/hook; rm -f $D/hook.log
logger -t trial "begin callbacks"; n=0
for k in $ORDER; do
	n=$((n+1)); l=$k$n; ifdown wan; ifdown wan6; sleep 2; umount -l $S4 2>/dev/null; umount -l $S6 2>/dev/null
	[ $k = C ] || { mount --bind $D/udhcpc.native $S4 && mount --bind $D/odhcp6c.native $S6 || exit 1; }
	umount -l /etc/udhcpc.user 2>/dev/null; [ $k != H ] || mount --bind $D/hook /etc/udhcpc.user || exit 1
	ubus monitor > $D/mon.$l 2>/dev/null & m=$!; sleep 1; report "$l down" $l
	a=$(ms); ifup wan; ucode -e 'sleep(300)'; wait_for reach; say "$l v4 reach_ms=$(($(ms)-a))"
	a=$(ms); ifup wan6; ucode -e 'sleep(300)'; wait_for reach6; say "$l v6 reach_ms=$(($(ms)-a))"
	sleep 6; report "$l connected" $l; snap $l
	loss=$(ping -c $HOLD -W1 1.1.1.1 | tail -n2 | tr '\n' ' '); report "$l after ${HOLD}s" $l; say "$l $loss"
	a=$(use wan); ubus call network.interface.wan renew; sleep 3; say "$l one v4 renew us=$(($(use wan)-a))"
	a=$(use wan6); ubus call network.interface.wan6 renew; sleep 3; say "$l one v6 renew us=$(($(use wan6)-a))"; snap $l.renew; kill $m
done
ifdown wan; ifdown wan6; sleep 2; for f in /etc/udhcpc.user $H4 $H6 $S4 $S6; do umount -l $f 2>/dev/null; done; ifup wan; ifup wan6; sleep 12; wait_for reach && touch $D/done
for s in $D/snap.cb.*; do cmp -s $D/snap.cb.C1 $s && echo "${s##*/} = C1" || { echo "${s##*/} differs from C1"; grep -vxFf $D/snap.cb.C1 $s | sed 's/^/   + /'; grep -vxFf $s $D/snap.cb.C1 | sed 's/^/   - /'; }; done
for f in $H4 $H6 $S4 $S6; do cmp $f /rom$f && echo "stock $f"; done; echo "mounts left: $(grep -cE 'netifd|udhcpc' /proc/mounts)"; cat $D/hook.log 2>/dev/null | sort | uniq -c; sleep 1; rmdir $G/wan $G/wan6 $G
echo "== log"; logread | sed -n "/trial: begin callbacks/,\$p" | grep -iE "netifd|dhcp6c|udhcpc|crash|segfault" | cut -c1-180 | tail -60
