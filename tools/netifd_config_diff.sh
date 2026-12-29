#!/bin/bash
# Config semantics of netifd-rs against the C netifd, from the 2026-12 audit of
# v0.4.1. Both sides get the same sandbox and the same commands; what they
# print must be identical:
#
#   routes    static routes after ifdown/ifup, after an edit of one route's
#             protocol, after a metric change and after a removal, with every
#             kernel event on the way; a type that moves one to the local table
#   proto     a kept link update, also with `ifname` (ppp's ipv6-up), and
#             protocol routes on an interface with a metric
#   options   ip6hint alignment, `auto off`, `disabled true`, `zone`
#   dynamic   add_dynamic across a reload, ifdown, a section taking over and
#             a second request; what its scripts make of the request's types
#   alias     `option device '@wired'`, two that arrive in one reload with the
#             interface below them, and the one ppp6-up creates itself
#   wireless  when a reload, ifdown or ifup runs a radio's handler, and with
#             which interfaces; a network that leaves its bridge
#   policy    IPv4 and IPv6 rules, changes, repeated reload and L3 ownership
#
# Two deliberate differences are asserted on the Rust side alone: a radio put
# back while it is being torn down starts again (decision 0026), and a route
# given an mtu stays in the kernel (decision 0027).
#
# Usage: sudo bash netifd_config_diff.sh <rootfs-files> <netifd-rs musl binary> [outdir]
#        bash netifd_config_diff.sh --selftest  (no root or image needed)
set -eu

# An empty or broken reference could make two failures look like agreement.
# Check each observation independently, before comparing the two runs.
check_reference() {
	awk '
		/(^| )172\.31\.0\.0\/16 via 10\.0\.0\.254 proto (99|openr)( |$)/ { proto = 1 }
		/(^| )10\.9\.0\.0\/24 via 10\.6\.6\.2 dev veth8 +metric 77( |$)/ { metric = 1 }
		/^##### / { ppp = /^##### alias: ppp6-up/ }
		ppp && !client { block = block $0 " " }
		ppp && $1 == "odhcp6c" && $NF == "ppp0" { client = 1 }

		function missing(what) { print "netifd_config_diff: C reference missing " what; failed = 1 }
		END {
			if (!proto) missing("172.31.0.0/16 with proto 99")
			if (!metric) missing("10.9.0.0/24 with metric 77")
			# status prints one field per line, once on either side of reload.
			if (gsub(/-- status wan_6 false true true ppp0 true /, "", block) != 2)
				missing("wan_6 on ppp0 before or after reload")
			if (!client) missing("odhcp6c on ppp0")
			if (failed) exit 2
		}
	'
}

if [ "${1:-}" = --selftest ]; then
	state=$'-- status wan_6\nfalse\ntrue\ntrue\nppp0\ntrue\n{}'
	sample="172.31.0.0/16 via 10.0.0.254 proto 99
10.9.0.0/24 via 10.6.6.2 dev veth8  metric 77
##### alias: ppp6-up with automatic IPv6
$state
$state
odhcp6c -P56 ppp0
##### dynamic: a second request
odhcp6c -P56 ppp0"
	check_reference <<<"$sample"
	# Remove one observation, leaving the other snapshot and later helpers intact.
	for missing in 172.31.0.0 10.9.0.0 wan_6 odhcp6c; do
		rc=0
		message=$(check_reference <<<"${sample/$missing/absent}") || rc=$?
		if [[ $rc != 2 || $message != *"$missing"* ]]; then
			echo "netifd_config_diff: expected rejection without $missing, got $rc: $message"
			exit 1
		fi
	done
	echo "netifd_config_diff: reference checks ok"
	exit 0
fi

[ "$(id -u)" -eq 0 ] || { echo "netifd_config_diff: NOT RUN -- needs root"; exit 2; }
rootfs=$1; cand=$2; out=${3:-/tmp/netifd-config-out}
mkdir -p "$out"; out=$(cd "$out" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
. "$here/netifd_test_ns.sh"
netifd_test_ns_init "$here" "$out"

run_side() {
	side=$1
	tmp=$(mktemp -d /tmp/owrt-netifd-config-XXXXXX); root=$tmp/root
	cp -a "$rootfs" "$root"
	chown -R root:root "$root/usr/share/acl.d"
	mkdir -p "$root/tmp/out" "$root/etc/config"
	[ "$side" = c ] || install -m 755 "$cand" "$root/sbin/netifd"
	for helper in usr/sbin/pppd usr/sbin/odhcp6c sbin/udhcpc; do
		rm -f "$root/$helper"
		printf '#!/bin/sh\necho "${0##*/} $*" >> /tmp/out/helpers\nexec sleep 1000\n' > "$root/$helper"
		chmod 755 "$root/$helper"
	done
	printf '#!/bin/sh\n:\n' > "$root/sbin/hotplug-call"; chmod 755 "$root/sbin/hotplug-call"

	cat > "$root/etc/config/network" <<'C'
config interface 'loopback'
	option device 'lo'
	option proto 'static'
	option ipaddr '127.0.0.1/8'

config globals 'globals'
	option ula_prefix 'fd11:2233:4400::/56'

config interface 'wired'
	option device 'veth0'
	option proto 'static'
	option ipaddr '10.0.0.1/24'

config route 'r1'
	option interface 'wired'
	option target '172.31.0.0/16'
	option gateway '10.0.0.254'

config route6 'r6'
	option interface 'wired'
	option target 'fd99::/48'

config interface 'aa'
	option device 'veth2'
	option proto 'static'
	option ipaddr '10.0.1.1/24'
	option ip6assign '60'
	option ip6hint '11'

config interface 'bb'
	option device 'veth4'
	option proto 'static'
	option ipaddr '10.0.2.1/24'
	option ip6assign '60'
	option ip6hint '1'

config interface 'autooff'
	option device 'veth6'
	option proto 'static'
	option ipaddr '10.0.3.1/24'
	option auto 'off'

config interface 'distrue'
	option device 'veth6'
	option proto 'static'
	option ipaddr '10.0.4.1/24'
	option disabled 'true'

config interface 'met'
	option device 'veth8'
	option proto 'dhcp'
	option metric '77'

config interface 'wan'
	option device 'veth10'
	option proto 'pppoe'
	option username 'u'
	option password 'p'
	option ipv6 '1'

config interface 'wan6'
	option device 'veth12'
	option proto 'dhcpv6'

config interface 'over'
	option device '@wired'
	option proto 'static'
	option ipaddr '10.0.6.1/24'

config device
	option name 'br-x'
	option type 'bridge'
	list ports 'veth16'

config interface 'brnet'
	option device 'br-x'
	option proto 'static'
	option ipaddr '10.0.7.1/24'

config device
	option name 'br-late'
	option type 'bridge'
	list ports 'nosuch0'

config interface 'late'
	option device 'br-late'
	option proto 'static'
	option ipaddr '10.0.8.1/24'
C
	cat > "$root/etc/config/wireless" <<'W'
config wifi-device 'radio0'
	option type 'fake'
	option channel '6'

config wifi-iface 'w0'
	option device 'radio0'
	option mode 'ap'
	option ssid 'x'

config wifi-iface 'w1'
	option device 'radio0'
	option mode 'ap'
	option ssid 'y'
	option network 'wired'

config wifi-iface 'w2'
	option device 'radio0'
	option mode 'ap'
	option ssid 'z'
	option network 'brnet'

config wifi-iface 'w3'
	option device 'radio0'
	option mode 'ap'
	option ssid 'l0'
	option network 'late'

config wifi-device 'radio9'
	option type 'fake'
	option channel '36'

config wifi-iface 'w9'
	option device 'radio9'
	option mode 'ap'
	option ssid 'l9'
	option network 'late'
W
	rm -f "$root"/lib/netifd/wireless/*
	cat > "$root/lib/netifd/wireless/fake.sh" <<'F'
#!/bin/sh
case "$2" in setup | teardown)
	echo "$3 $2" $(jsonfilter -s "$4" -e '@.config.txpower' -e '@.config.noscan' -e '@.interfaces[*].name') >> /tmp/out/handler ;;
esac
. /lib/netifd/netifd-wireless.sh
init_wireless_driver "$@"
drv_fake_init_device_config() { config_add_string channel; config_add_int txpower; config_add_boolean noscan; }
drv_fake_init_iface_config() { config_add_string ssid; }
drv_fake_setup() {
    if [ "$1" = radio8 ]; then wireless_add_vif 01 sta-late; fi
    wireless_set_up
}
drv_fake_teardown() { sleep 4; }
drv_fake_cleanup() { :; }
add_driver fake
drv_bad_init_device_config() { :; }
drv_bad_init_iface_config() { :; }
drv_bad_setup() { :; }
drv_bad_teardown() { :; }
drv_bad_cleanup() { :; }
add_driver bad
F
	chmod 755 "$root/lib/netifd/wireless/fake.sh"

	cat > "$root/tmp/drive.sh" <<'R'
reload() { uci commit "${1:-network}"; ubus call network reload; sleep 3; }
kernel() {
	echo "-- kernel $1"
	ip -o addr show dev "$1" | sed -E 's/^[0-9]+: //; s/ *\\.*//; s/ (tentative|dynamic)//g' | grep -v fe80
	ip -4 route show dev "$1"
	ip -6 route show dev "$1" | grep -v 'fe80\|ff00'
}
status() {
	echo "-- status $1"
	ubus call "network.interface.$1" status | jsonfilter -e '@.up' -e '@.pending' -e '@.available' \
		-e '@.device' -e '@.l3_device' -e '@.metric' -e '@.dynamic' -e '@.data' \
		-e '@["ipv4-address"][*].address' -e '@["ipv6-address"][*].address' \
		-e '@["ipv6-prefix"][*].address' -e '@.route[*].target' -e '@["dns-server"][*]' -e '@.updated'
}
say() { echo "##### $*"; }

# everything a helper was started with since the last call
helpers() { sort /tmp/out/helpers; : > /tmp/out/helpers; }
# every handler run since the last call; two radios have no fixed order
handler() { sleep "${1:-0}"; sort /tmp/out/handler; : > /tmp/out/handler; }

say helpers; helpers
# The bridge of `late` has no port: it exists because a radio asks for it. The
# C runs the first radio's handler twice for that, with the same config.
say 'wireless: startup'; cp /tmp/out/handler /tmp/out/startup; handler | uniq; status late
ubus call network.wireless status | jsonfilter -e '@[*].up'
say routes; kernel veth0; status wired
ubus call network.interface.wired down; sleep 2; kernel veth0
ubus call network.interface.wired up; sleep 2; say 'routes: after ifdown and ifup'; kernel veth0; status wired
uci set network.r1.proto=99; reload; say 'routes: proto 99'
uci set network.wired.metric=9; uci set network.r2=route; uci set network.r2.interface=wired
uci set network.r2.target=172.30.0.0/16; reload; say 'routes: metric 9 and a second route'; kernel veth0
uci delete network.r1; reload; say 'routes: first route removed'; kernel veth0
say 'routes: the first of an interface'; uci set network.r3=route; uci set network.r3.interface=aa
uci set network.r3.target=172.29.0.0/16; reload; status aa
uci set network.r3.mtu=1430; reload; ip route show 172.29.0.0/16 > /tmp/out/mtu
uci set network.r3.mtu=1420; reload; kernel veth2
say 'routes: a type with a table of its own'
uci delete network.r3.mtu
for type in local '' local blackhole ''; do
	if [ -n "$type" ]; then uci set network.r3.type=$type; else uci delete network.r3.type; fi
	reload; echo "-- type '$type'"; ip -4 route show table local | grep '^local 172\|^172'; ip -4 route show | grep 172.29
done
uci delete network.r3; reload; kernel veth2

say 'bridge: tagged, primary, local and removal'
vlans() {
	reload
	ubus call network.device status '{"name":"br-x"}' | jsonfilter -e '@["bridge-vlans"][*].id' -e '@["bridge-vlans"][*].local' -e '@["bridge-vlans"][*].ports[*]' || :
}
uci set network.v76=bridge-vlan
uci set network.v76.device=br-x
uci set network.v76.vlan=76
uci add_list network.v76.ports=veth16:t
uci set network.v79=bridge-vlan
uci set network.v79.device=br-x
uci set network.v79.vlan=79
uci set network.v79.local=0
uci add_list network.v79.ports='veth16:u*'
vlans
uci set network.v79.local=1
uci set network.v79.ports=veth16:t
uci set network.v76.ports='veth16:u*'
vlans
uci delete network.v79; vlans
uci delete network.v76; vlans

say 'alias: the interface below goes down and comes back'; status over; kernel veth0
ubus call network.interface.wired down; sleep 2; status over; kernel veth0
ubus call network.interface.wired up; sleep 2; status over; kernel veth0
say 'alias: reload, and onto another interface'; reload; status over
uci set network.over.device=@aa; reload; status over; kernel veth0; kernel veth2
uci set network.over.device=@wired; reload; status over
say 'alias: new together with the interface below it'
uci batch <<B
set network.np=interface
set network.np.device=veth14
set network.np.proto=static
set network.np.ipaddr=10.11.1.1/24
set network.na=interface
set network.na.device=@np
set network.na.proto=static
set network.na.ipaddr=10.11.2.1/24
set network.nz=interface
set network.nz.device=@np
set network.nz.proto=static
set network.nz.ipaddr=10.11.3.1/24
B
for again in '' ' again'; do reload; echo "reload$again"; status na; status nz; kernel veth14; done
uci delete network.np; uci delete network.na; uci delete network.nz; reload; kernel veth14

say options; ubus list 'network.interface.*'; kernel veth2; kernel veth4; kernel veth6
uci set network.aa.zone=guest; reload; status aa

say 'proto: routes follow the interface metric'
ubus call network.interface.met notify_proto '{"action":0,"link-up":true,"ipaddr":[{"ipaddr":"10.6.6.1","mask":"255.255.255.0"}],"routes":[{"target":"10.9.0.0","netmask":"24","gateway":"10.6.6.2"},{"target":"0.0.0.0","netmask":"0","gateway":"10.6.6.2"}]}'
sleep 1; kernel veth8
say 'proto: keep without the prefix'
ubus call network.interface.wan6 notify_proto '{"action":0,"link-up":true,"ip6addr":[{"ipaddr":"2001:db8:1::2","mask":"64"}],"ip6prefix":["2001:db8:100::/56,3000,3600"]}'
sleep 1; status wan6; kernel veth2
ubus call network.interface.wan6 notify_proto '{"action":0,"link-up":true,"keep":true,"dns":["2001:db8::53"]}'
sleep 1; status wan6; kernel veth2
say 'proto: ppp-up, then ppp6-up'
# The addresses are pppd's own (`address-external`), so only the status counts.
export IFNAME=ppp0
( export IPLOCAL=100.64.1.2 IPREMOTE=100.64.0.1 DNS1=9.9.9.9; sh /lib/netifd/ppp-up x x x x x wan ); sleep 1; status wan
( export LLLOCAL=fe80::1234; sh /lib/netifd/ppp6-up x x x x x wan ); sleep 1; status wan
say 'alias: ppp6-up with automatic IPv6'; : > /tmp/out/helpers
( export LLLOCAL=fe80::1234 AUTOIPV6=1 REQPREFIX=56 NORELEASE=1 PEERDNS=0; sh /lib/netifd/ppp6-up x x x x x wan )
sleep 2; status wan_6; reload; status wan_6; helpers
ubus call network.interface.wan down; sleep 7; status wan; ubus list network.interface.wan_6 2>/dev/null

say 'dynamic: a second request'
twice() { ubus call network add_dynamic "$1"; sleep 2; status dyn2; kernel veth14; }
twice '{"name":"dyn2","device":"veth14","proto":"static","ipaddr":["10.10.11.1/24"],"metric":5}'
twice '{"name":"dyn2","device":"veth14","proto":"static","ipaddr":["10.10.11.1/24"],"metric":6}'
twice '{"name":"dyn2","device":"veth14","proto":"static","ipaddr":["10.10.11.1/24"],"metric":6}'
twice '{"name":"dyn2","device":"veth14","proto":"static","ipaddr":["10.10.12.1/24"],"metric":6}' 2>/dev/null
ubus list network.interface.dyn2 2>/dev/null
say 'dynamic: typed options'; helpers > /dev/null
for request in '{"name":"t4","device":"veth14","proto":"dhcp","broadcast":"true","norelease":"true","hostname":"a"}' \
	'{"name":"t4","device":"veth14","proto":"dhcp","broadcast":true,"norelease":true,"hostname":"a"}' \
	'{"name":"t4","device":"veth14","proto":"dhcpv6","reqprefix":56,"norelease":true}' \
	'{"name":"t4","device":"veth14","proto":"dhcpv6","reqprefix":"60","norelease":"1","noslaaconly":"true"}'; do
	ubus call network add_dynamic "$request"; sleep 2; status t4; helpers
	ubus call network.interface.t4 down 2>/dev/null; sleep 7
done
say 'dynamic: static interface, reload, ifdown'
ubus call network add_dynamic '{"name":"dyn0","device":"veth14","proto":"static","ipaddr":["10.7.7.1/24"],"zone":"zz"}'
sleep 2; status dyn0; reload; status dyn0; kernel veth14
# the C may remove the object before it answers
ubus call network.interface.dyn0 down 2>/dev/null; sleep 2; ubus list network.interface.dyn0 2>/dev/null
say 'dynamic: a section takes the name'
ubus call network add_dynamic '{"name":"dyn1","device":"veth14"}'; sleep 1; status dyn1
uci batch <<B
set network.dyn1=interface
set network.dyn1.device=veth14
set network.dyn1.proto=static
set network.dyn1.ipaddr=10.8.8.1/24
B
reload; status dyn1; ubus call network.interface.dyn1 down; sleep 2; ubus list network.interface.dyn1

say 'wireless: reordered and undeclared options'; handler > /dev/null
uci delete wireless.radio0.type; uci set wireless.radio0.note=hello; uci set wireless.radio0.type=fake
uci set wireless.w0.note=hello; reload wireless; handler
say 'wireless: another channel'; uci set wireless.radio0.channel=1; reload wireless; handler
for value in 0 0x10 16 1.5 x x; do
	say "wireless: txpower $value"; uci set wireless.radio0.txpower=$value; reload wireless; handler
	ubus call network.wireless status | jsonfilter -e '@.radio0.config.txpower'
done
uci delete wireless.radio0.txpower; reload wireless; handler
say 'wireless: a boolean that is none'; uci set wireless.radio0.noscan=on; reload wireless; handler
reload wireless; handler; uci delete wireless.radio0.noscan; reload wireless; handler
for net in wired brnet aa; do
	say "wireless: $net goes down and comes back"
	ubus call network.interface.$net down; handler 3; ubus call network.interface.$net up; handler 3
	# The C deletes a bridge on ifdown and runs the handler once more for the
	# new one's index; netifd-rs keeps the bridge.
	reload; [ $net = brnet ] && handler > /dev/null || handler
done
# On the way back the C makes the bridge anew and runs the handler a second
# time for its index, with the same config.
for device in veth14 br-x; do
	say "wireless: brnet moves to $device"
	uci set network.brnet.device=$device; reload; handler 3 | uniq; reload; handler
done
say 'wireless: a radio that has given up'
uci set wireless.radio1=wifi-device; uci set wireless.radio1.type=bad; reload wireless; handler 3
reload wireless; handler 3
uci delete wireless.radio1; reload wireless; handler > /dev/null
cp /etc/config/wireless /tmp/wireless
uci delete wireless.w0; uci delete wireless.w1; uci delete wireless.w2; uci delete wireless.w3; uci delete wireless.radio0; uci commit wireless; ubus call network reload; sleep 1
cp /tmp/wireless /etc/config/wireless; ubus call network reload; sleep 10
ubus call network.wireless status | jsonfilter -e '@.radio0.up' > /tmp/out/radio
say 'wireless: standalone device appears after the handler is ready'
uci set network.air=interface; uci set network.air.proto=static
uci set network.air.ipaddr=192.0.2.73/24; uci commit network
uci set wireless.radio8=wifi-device; uci set wireless.radio8.type=fake
uci set wireless.client=wifi-iface; uci set wireless.client.device=radio8
uci set wireless.client.mode=sta; uci set wireless.client.network=air; reload wireless
ip link add sta-late type dummy; ip link set sta-late up; sleep 2
status air; reload; status air
ip link del sta-late; sleep 2
ubus call network.interface.air status | jsonfilter -e '@.up' -e '@.available'
say 'policy: both families, disabled, duplicate priorities and late interface'
rules() { ip -4 rule show; ip -6 rule show; }
uci batch <<'P'
set network.rp=rule
set network.rp.src=192.0.2.0/24
set network.rp.lookup=1001
set network.rp.in=wired
set network.rp.mark=0x2a/0xff
set network.rp.ipproto=6
set network.rp.sport=1000-1002
set network.rp.dport=443
set network.rp.uidrange=1-65534
set network.rp.suppress_prefixlength=10
set network.ignored=rule
set network.ignored.disabled=1
set network.ignored.dest=198.19.70.6/32
set network.ignored.lookup=1001
set network.reject=rule
set network.reject.dest=198.19.70.5/32
set network.reject.action=blackhole
set network.same=rule
set network.same.priority=2
set network.same.dest=198.19.70.4/32
set network.same.lookup=200
set network.rp6=rule6
set network.rp6.dest=2001:db8:ac::/64
set network.rp6.lookup=155
set network.rp6.out=wired
P
reload; rules; reload; rules
ubus call network.interface.wired down; sleep 1; rules
ubus call network.interface.wired up; sleep 1; rules
uci delete network.same; uci set network.rp.lookup=201; reload; rules
uci delete network.reject; uci delete network.rp; uci delete network.rp6; reload; rules
exit 0
R
	"$NETIFD_TEST_NS_EXEC" /bin/sh -eu -c '
		root=$1
		mount --make-rprivate /; mount -t sysfs sysfs /sys
		mount -t proc proc "$root/proc"; mount -t sysfs sysfs "$root/sys"
		mount -t tmpfs -o mode=1777 tmpfs "$root/dev"
		mknod -m 666 "$root/dev/null" c 1 3; mknod -m 666 "$root/dev/urandom" c 1 9
		mknod -m 666 "$root/dev/zero" c 1 5
		ip link set lo up
		i=0; while [ $i -lt 18 ]; do
			ip link add veth$i type veth peer name veth$((i+1))
			ip link set veth$i up; ip link set veth$((i+1)) up; i=$((i+2))
		done
		ip link add ppp0 type dummy; ip link set ppp0 up
		# busybox ip shows no protocol, and only the events tell whether an
		# unchanged route was left alone
		ip monitor route dev veth0 > "$root/tmp/out/monitor" &
		chroot "$root" /bin/sh -c "mkdir -p /var/run/ubus /var/lock /var/state
			/sbin/ubusd > /tmp/out/ubusd.log 2>&1 & sleep 1
			/sbin/netifd > /tmp/out/netifd.log 2>&1 & sleep 5
			/bin/sh /tmp/drive.sh"
	' sh "$root" > "$out/$side.txt" 2> "$out/$side.err" || echo "driver exit $?" >> "$out/$side.txt"
	{ echo '##### static route events on veth0'; grep '172\.3' "$root/tmp/out/monitor"; } >> "$out/$side.txt"
	mtu=$(cat "$root/tmp/out/mtu"); startup=$(wc -l < "$root/tmp/out/startup")
	cp "$root/tmp/out/netifd.log" "$out/$side.log"
	radio=$(cat "$root/tmp/out/radio" 2>/dev/null || true)
	rm -rf "$tmp"
}

fail=0
run_side c
check_reference < "$out/c.txt" || { tail -20 "$out/c.txt"; exit 2; }
[ "$(grep -c '^192\.0\.2\.73$' "$out/c.txt")" = 2 ] || { echo 'missing standalone address before or after reload'; tail -22 "$out/c.txt"; exit 2; }
if [ "$(grep -c 'lookup 1001' "$out/c.txt")" != 3 ] || [ "$(grep -c 'lookup 155' "$out/c.txt")" != 4 ] || grep -q '198\.19\.70\.6' "$out/c.txt"; then
    echo 'missing reference policy rule transitions'; tail -70 "$out/c.txt"; exit 2
fi
[ -z "$mtu" ] || { echo "the C kept a route given an mtu; decision 0027 no longer applies"; fail=1; }
run_side rs
[ -n "$mtu" ] || { echo "a route given an mtu left the kernel"; fail=1; }
diff -u "$out/c.txt" "$out/rs.txt" || fail=1
[ "$startup" = 2 ] || { echo "two radios took $startup handler runs to start"; fail=1; }
[ "$radio" = true ] || { echo "a radio put back during its teardown is up='$radio', wanted true"; fail=1; }
[ $fail -eq 0 ] && echo "netifd_config_diff: identical ($(wc -l < "$out/c.txt") lines)"
exit $fail
