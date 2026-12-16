#!/bin/sh /etc/rc.common
# Use the programs in /trial for exactly one boot. The start link is deleted
# and synced before anything is replaced, so any later boot, including one
# after a power cut, is stock. Without two access points, LAN and WAN within
# LIMIT seconds the router restarts by itself.
START=00
LIMIT=150

healthy() {
	[ "$(cat /sys/class/net/phy*-ap0/operstate 2>/dev/null | grep -c up)" = 2 ] &&
	[ "$(ifstatus lan | jsonfilter -e @.up)$(ifstatus wan | jsonfilter -e @.up)" = truetrue ]
}
watch() {
	while ! healthy; do
		[ "$(cut -d. -f1 /proc/uptime)" -lt "$LIMIT" ] || {
			echo "trial: unhealthy after ${LIMIT}s, restarting into stock" > /dev/kmsg
			# A hung module loader blocks a kernel mount and with it every
			# sync, so nothing here may wait for one.
			(dmesg > /trial/failed.dmesg; sync) & sleep 3
			reboot & sleep 15; reboot -nf; }
		sleep 3
	done
	echo "trial: healthy" > /dev/kmsg
}
boot() {
	# An overlay that is not marked ready is wiped at the next boot, which
	# would bring the link back: refuse to start there.
	[ "$(readlink /overlay/.fs_state)" = 2 ] || return 1
	rm -f /etc/rc.d/S00trial; sync; [ ! -e /etc/rc.d/S00trial ] || return 1
	watch < /dev/null > /dev/null 2>&1 &
	for f in /sbin/kmodloader /sbin/urngd /sbin/urandom_seed /usr/bin/getrandom; do
		[ ! -x "/trial/${f##*/}" ] || mount --bind "/trial/${f##*/}" "$f"
	done
	echo "trial: native programs for this boot only" > /dev/kmsg
}
start() { :; }
