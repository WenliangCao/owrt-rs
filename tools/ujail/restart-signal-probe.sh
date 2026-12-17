#!/bin/sh
# Device/VM check for the dnsmasq reload race: procd restarts a jailed
# instance and, as dnsmasq's reload_service does, signals it right away.
# Prints how many of N tries have the new instance running one second later.
#   ssh router 'N=10 sh -s' < tools/ujail/restart-signal-probe.sh
N=${N:-10}
set_cmd() {
	ubus call service set "{\"name\":\"ujail-probe\",\"instances\":{\"i\":{\"command\":[\"/bin/sh\",\"-c\",\"trap 'exit 0' TERM; while :; do sleep 1; done\",\"$1\"],\"jail\":{\"name\":\"ujail-probe\",\"log\":true},\"no_new_privs\":true,\"respawn\":[\"3600\",\"5\",\"5\"]}}}"
}
ok=0 i=0
while [ "$i" -lt "$N" ]; do
	set_cmd A; sleep 2; set_cmd B
	ubus call service signal '{"name":"ujail-probe","signal":1}'
	sleep 1
	[ "$(ubus call service list '{"name":"ujail-probe"}' | jsonfilter -e '@["ujail-probe"].instances.i.running')" = true ] && ok=$((ok+1))
	ubus call service delete '{"name":"ujail-probe"}'; sleep 1
	i=$((i+1))
done
echo "restart+signal: $ok/$N running after 1 s"
