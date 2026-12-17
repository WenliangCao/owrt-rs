#!/bin/sh
# Device/VM check for the restart-then-notice race: procd restarts an
# instance and, as dnsmasq's reload_service does, sends SIGHUP at once. The
# payload installs its HUP handler 1 s after it starts, like a daemon that
# reads its configuration first. Prints, for a plain and a jailed instance,
# how many of N tries keep the new process running and see the HUP.
#   ssh router 'N=5 sh -s' < tools/ujail/restart-signal-probe.sh
N=${N:-5}
mark=/tmp/ujail-probe.hup
set_cmd() { # VERSION JAIL
	ubus call service set "{\"name\":\"ujail-probe\",\"instances\":{\"i\":{\"command\":[\"/bin/sh\",\"-c\",\"sleep 1; trap 'echo hup > $mark' HUP; while :; do sleep 1; done\",\"$1\"],\"respawn\":[\"3600\",\"5\",\"5\"]$2}}}"
}
for kind in plain jail; do
	jail=
	[ "$kind" = jail ] && jail=',"jail":{"name":"ujail-probe","log":true,"mount":{"/tmp":"1"}},"no_new_privs":true'
	alive=0 seen=0 i=0
	while [ "$i" -lt "$N" ]; do
		rm -f "$mark"
		set_cmd A "$jail"; sleep 2; set_cmd B "$jail"
		ubus call service signal '{"name":"ujail-probe","signal":1}'
		pid=$(ubus call service list '{"name":"ujail-probe"}' | jsonfilter -e '@["ujail-probe"].instances.i.pid')
		sleep 3
		now=$(ubus call service list '{"name":"ujail-probe"}' | jsonfilter -e '@["ujail-probe"].instances.i.pid')
		[ -n "$now" ] && [ "$now" = "$pid" ] && alive=$((alive+1))
		[ -s "$mark" ] && seen=$((seen+1))
		ubus call service delete '{"name":"ujail-probe"}'; sleep 1
		i=$((i+1))
	done
	echo "$kind: still running $alive/$N, HUP received $seen/$N"
done
rm -f "$mark"
