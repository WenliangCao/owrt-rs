#!/bin/sh
# Control-plane workload, run on the router: ssh openwrt 'N=50 sh -s' < perf-load.sh
# Each case runs N times in a loop; one line per case with wall-clock and
# CPU time per operation (BusyBox time, 10 ms resolution over the loop).
# Writes only under /tmp: UCI edits go to a private copy of /etc/config.
N=${N:-50}
cfg=/tmp/perf-uci; rm -rf $cfg; cp -a /etc/config $cfg
bench() { # NAME COMMAND
	name=$1; shift
	out=$( { time sh -c 'i=0; while [ $i -lt '"$N"' ]; do '"$*"' >/dev/null 2>&1; i=$((i+1)); done'; } 2>&1 )
	echo "$out" | awk -v name="$name" -v n="$N" '
		function sec(m, s) { sub("m","",m); sub("s","",s); return m*60 + s }
		/^real/ { r = sec($2,$3) } /^user/ { u = sec($2,$3) } /^sys/ { s = sec($2,$3) }
		END { printf "op %-22s n=%d wall_ms=%.2f cpu_ms=%.2f\n", name, n, r*1000/n, (u+s)*1000/n }'
}
echo "# N=$N version $(jsonfilter -i /usr/share/owrt-control-plane/release.json -e @.version)"
bench uci_show_all        uci -q show
bench uci_get             uci -q get network.lan.proto
bench uci_set_commit      "uci -c $cfg set system.@system[0].notes=perf\$i && uci -c $cfg commit system"
bench ubus_board          ubus call system board
bench ubus_if_dump        ubus call network.interface dump
bench ubus_service_list   ubus call service list
bench ubus_file_list      "ubus call file list '{\"path\":\"/etc/config\"}'"
bench luci_devices        ubus call luci-rpc getNetworkDevices
bench luci_wireless       ubus call luci-rpc getWirelessDevices
bench ifstatus_wan        ifstatus wan
bench fw4_print           fw4 print
bench reload_config_same  reload_config
bench logread_100         logread -l 100
bench dns_cached          nslookup openwrt.org 127.0.0.1
bench http_luci_login     uclient-fetch -q -O /dev/null http://127.0.0.1/cgi-bin/luci
bench http_static         uclient-fetch -q -O /dev/null http://127.0.0.1/luci-static/resources/icons/ethernet.svg
rm -rf $cfg
