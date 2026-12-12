#!/bin/bash
# Config semantics of netifd-rs against the C netifd, from the 2026-12 audit of
# v0.4.1. Both sides get the same sandbox and the same commands; what they
# print must be identical:
#
#   routes    static routes after ifdown/ifup, after an edit of one route's
#             protocol, after a metric change and after a removal
#   proto     a kept link update, also with `ifname` (ppp's ipv6-up), and
#             protocol routes on an interface with a metric
#   options   ip6hint alignment, `auto off`, `disabled true`, `zone`
#   dynamic   add_dynamic across a reload, ifdown, and a section taking over
#   wireless  a reload restarts a radio only for options its handler reads
#
# One deliberate difference is asserted on the Rust side alone: a radio put
# back while it is being torn down starts again (decision 0026).
#
# Usage: sudo bash netifd_config_diff.sh <rootfs-files> <netifd-rs musl binary> [outdir]
set -eu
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
		printf '#!/bin/sh\nexec sleep 1000\n' > "$root/$helper"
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
C
	cat > "$root/etc/config/wireless" <<'W'
config wifi-device 'radio0'
	option type 'fake'
	option channel '6'

config wifi-iface 'w0'
	option device 'radio0'
	option mode 'ap'
	option ssid 'x'
W
	rm -f "$root"/lib/netifd/wireless/*
	cat > "$root/lib/netifd/wireless/fake.sh" <<'F'
#!/bin/sh
. /lib/netifd/netifd-wireless.sh
init_wireless_driver "$@"
drv_fake_init_device_config() { config_add_string channel; }
drv_fake_init_iface_config() { config_add_string ssid; }
drv_fake_setup() { echo setup >> /tmp/out/handler; wireless_set_up; }
drv_fake_teardown() { echo teardown >> /tmp/out/handler; sleep 4; }
drv_fake_cleanup() { :; }
add_driver fake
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
	ubus call "network.interface.$1" status | jsonfilter -e '@.up' -e '@.dynamic' -e '@.data' \
		-e '@["ipv4-address"][*].address' -e '@["ipv6-address"][*].address' \
		-e '@["ipv6-prefix"][*].address' -e '@.route[*].target' -e '@["dns-server"][*]' -e '@.updated'
}
say() { echo "##### $*"; }

say routes; kernel veth0; status wired
ubus call network.interface.wired down; sleep 2; kernel veth0
ubus call network.interface.wired up; sleep 2; say 'routes: after ifdown and ifup'; kernel veth0; status wired
uci set network.r1.proto=99; reload; say 'routes: proto 99'
uci set network.wired.metric=9; uci set network.r2=route; uci set network.r2.interface=wired
uci set network.r2.target=172.30.0.0/16; reload; say 'routes: metric 9 and a second route'; kernel veth0
uci delete network.r1; reload; say 'routes: first route removed'; kernel veth0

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

say 'wireless: reordered and undeclared options'; : > /tmp/out/handler
uci delete wireless.radio0.type; uci set wireless.radio0.note=hello; uci set wireless.radio0.type=fake
uci set wireless.w0.note=hello; reload wireless; cat /tmp/out/handler
say 'wireless: another channel'; uci set wireless.radio0.channel=1; reload wireless; cat /tmp/out/handler
cp /etc/config/wireless /tmp/wireless
uci delete wireless.w0; uci delete wireless.radio0; uci commit wireless; ubus call network reload; sleep 1
cp /tmp/wireless /etc/config/wireless; ubus call network reload; sleep 10
ubus call network.wireless status | jsonfilter -e '@.radio0.up' > /tmp/out/radio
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
		i=0; while [ $i -lt 16 ]; do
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
	# Installs only. For a changed route the C adds the new one and lets the
	# kernel refuse the stale delete; netifd-rs deletes first, so that a delete
	# the kernel would accept cannot take the new route with it.
	{ echo '##### static routes installed on veth0'; grep '^172\.3' "$root/tmp/out/monitor"; } >> "$out/$side.txt"
	cp "$root/tmp/out/netifd.log" "$out/$side.log"
	radio=$(cat "$root/tmp/out/radio" 2>/dev/null || true)
	rm -rf "$tmp"
}

fail=0
run_side c
# an empty or broken reference would make two failures look like agreement
grep -q '^172.31.0.0/16 via 10.0.0.254 proto \(99\|openr\)' "$out/c.txt" &&
	grep -q '10.9.0.0/24 via 10.6.6.2 dev veth8 *metric 77' "$out/c.txt" ||
	{ echo "netifd_config_diff: the C side did not run as expected"; tail -20 "$out/c.txt"; exit 2; }
run_side rs
diff -u "$out/c.txt" "$out/rs.txt" || fail=1
[ "$radio" = true ] || { echo "a radio put back during its teardown is up='$radio', wanted true"; fail=1; }
[ $fail -eq 0 ] && echo "netifd_config_diff: identical ($(wc -l < "$out/c.txt") lines)"
exit $fail
