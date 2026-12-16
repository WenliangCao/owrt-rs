#!/bin/sh
# Swap one WAN client between stock and native, with the stock callbacks kept.
#   wan-live.sh DIR udhcpc|odhcp6c [HOLD] [ORDER]
# DIR holds udhcpc-rs / odhcp6c-rs. Nothing is written to flash: netifd's
# protocol handler is bind-mounted so that a wrapper picks the client, and the
# callback is bind-mounted with a recorder that then runs the stock script.
# Both lanes go through both; the client and its callbacks get a cgroup each,
# so their CPU time is counted apart and in microseconds.
# The WAN drops for each reconnect, so start it detached:
#   setsid sh wan-live.sh DIR udhcpc >DIR/udhcpc.log 2>&1 </dev/null &
# QUICK=1 only reconnects, for a distribution of connection times.
# guard.sh, written below, restores on its own if this script dies.
G=/sys/fs/cgroup/trial
D=$1 P=$2 HOLD=${3:-125} ORDER=${4:-"C R C R"}
case $P in
udhcpc) I=wan H=/lib/netifd/proto/dhcp.sh S=/lib/netifd/dhcp.script T='1.1.1.1' V='' ;;
odhcp6c) I=wan6 H=/lib/netifd/proto/dhcpv6.sh S=/lib/netifd/dhcpv6.script T='2606:4700:4700::1111' V=-6 ;;
*) exit 2 ;;
esac
say() { echo "$(cut -d' ' -f1 /proc/uptime) $*"; }
client() { head -n1 $G/client/cgroup.procs; }
up() { ifstatus $I | jsonfilter -e '@.up'; }
ms() { awk '{printf "%d\n", $1*1000}' /proc/uptime; }
wait_for() { i=$(($(ms)+60000)); until "$@" >/dev/null 2>&1; do [ $(ms) -lt $i ] || { say "TIMEOUT: $*"; return 1; }; ucode -e 'sleep(100)'; done; }
is_up() { [ "$(up)" = true ]; }
reach() { ping $V -c1 -W1 $T; }
# Everything the client decided: interface data, addresses, routes, resolver.
snap() {
	{ ifstatus $I | jsonfilter -e '@["ipv4-address"]' -e '@["ipv6-address"]' -e '@["ipv6-prefix"]' -e '@.route' -e '@["dns-server"]' -e '@["dns-search"]' -e '@.data'
	ip $V addr show dev wan | grep inet; ip ${V:--4} route show table all | grep -w wan; cat /tmp/resolv.conf.d/resolv.conf.auto; } |
	sed -E 's/("(preferred|valid)": )[0-9]+/\1N/g; s/(valid_lft|preferred_lft|expires) [0-9]+(sec)?/\1 N/g; s/(,)[0-9]+(,[0-9]+)/\1N/g' > $D/snap.$P.$1
}
use() { awk '/^usage/{print $2}' $G/$1/cpu.stat; }
cost() {
	p=$(client); [ -n "$p" ] || { say "$1 NO CLIENT"; return; }
	say "$1 exe=$(sha256sum < /proc/$p/exe | cut -c1-8) cpu_us=$(use client) callback_us=$(use callback) $(grep -E 'VmRSS|RssAnon|^vol|^nonvol' /proc/$p/status | tr -s '\t\n ' ' ') callbacks=$(grep -c '^==' $D/cb.$P.$2)"
}
reconnect() {
	a=$(ms); ifup $I; ucode -e 'sleep(300)'; wait_for is_up; b=$(ms); wait_for reach; c=$(ms); say "$1 reconnect up_ms=$((b-a)) reach_ms=$((c-a))"
}
cat > $D/guard.sh <<G
i=0; while [ ! -e $D/done ] && [ \$i -lt 1500 ]; do sleep 1; i=\$((i+1)); kill -0 $$ 2>/dev/null || break; done
sleep 2; [ -e $D/done ] && { echo fine; exit 0; }
echo restoring; umount -l $H; umount -l $S; ifup $I; sleep 60
ping $V -c3 $T >/dev/null || { echo rebooting; mkdir -p /root/trial; cp $D/*.log /root/trial/; sync; reboot; }
G
rm -f $D/done $D/cb.$P.* ; setsid sh $D/guard.sh > $D/guard.log 2>&1 </dev/null &
cp $S $D/$P.script; mkdir -p $D/C $D/R $G/client $G/callback
cp $D/$P-rs $D/R/$P; chmod 755 $D/R/$P; ln -sf $(readlink -f $(command -v $P)) $D/C/$P
cat > $D/$P.start <<R
#!/bin/sh
echo \$\$ > $G/client/cgroup.procs; read -r k < $D/lane; exec $D/\${k%%[0-9]*}/$P "\$@"
R
sed "/proto_run_command/s#\" $P #\" $D/$P.start #" $H > $D/$P.handler; chmod 755 $D/$P.handler $D/$P.start
grep -q "$D/$P.start" $D/$P.handler || exit 1
cat > $D/$P.recorder <<R
#!/bin/sh
echo \$\$ > $G/callback/cgroup.procs; read -r k < $D/lane; { echo "== \$(cut -d' ' -f1 /proc/uptime) \$*"; env | grep -vE '^(_|SHLVL|PWD|OLDPWD)=' | sort; } >> $D/cb.$P.\$k
. $D/$P.script
R
chmod 755 $D/$P.recorder
logger -t trial "begin $P"; n=0; echo C0 > $D/lane; ifdown $I; mount --bind $D/$P.recorder $S && mount --bind $D/$P.handler $H || exit 1
for k in $ORDER; do
	n=$((n+1)); l=$k$n; ifdown $I; sleep 2
	[ -z "$(client)" ] || say "client still running after ifdown"
	say "down: addr=$(ip ${V:--4} addr show dev wan scope global | grep -c inet) routes=$(ip ${V:--4} route | grep -cw wan) cpu_us=$(use client) callback_us=$(use callback)"
	echo $l > $D/lane; reconnect $l; [ -z "$QUICK" ] || { sleep 16; cost "$l" $l; continue; }; sleep 5; cost "$l start" $l; snap $l
	loss=$(ping $V -c $HOLD -W1 $T | tail -n2 | tr '\n' ' '); cost "$l after ${HOLD}s" $l; say "$l $loss"
	ubus call network.interface.$I renew; sleep 4; cost "$l after forced renew" $l; snap $l.renew; say "$l state after renew: $(cmp -s $D/snap.$P.$l $D/snap.$P.$l.renew && echo same || echo changed)"
	[ $n -le 2 ] || continue
	a=$(ms); kill -9 $(client); sleep 1; wait_for is_up; wait_for reach; say "$l killed with KILL, back after $(($(ms)-a))ms, client=$(client)"
	a=$(ms); ip link set wan down; sleep 3; ip link set wan up; wait_for is_up; wait_for reach; say "$l link down 3s, back after $(($(ms)-a))ms"; sleep 5; snap $l.link
done
ifdown $I; sleep 2; umount -l $H; umount -l $S; ifup wan; ifup wan6; sleep 12; say "restored: $(up) exe=$(sha256sum < /proc/$(pidof $P | cut -d' ' -f1)/exe | cut -c1-8)"; wait_for reach && touch $D/done
for s in $D/snap.$P.*; do cmp -s $D/snap.$P.C1 $s && echo "${s##*/} = C1" || { echo "${s##*/} differs from C1"; grep -vxFf $D/snap.$P.C1 $s | sed 's/^/   + /'; grep -vxFf $s $D/snap.$P.C1 | sed 's/^/   - /'; }; done
cmp $H /rom$H && cmp $S /rom$S && echo "stock files back"; echo "mounts left: $(grep -c netifd /proc/mounts)"; sleep 1; rmdir $G/client $G/callback $G
echo "== log"; logread | sed -n "/trial: begin $P/,\$p" | grep -iE "netifd|$P|crash|segfault|dhcp.*err" | cut -c1-180 | tail -80
