#!/bin/sh
# Let main's httpd and cgi-io take over LuCI's own ports for a moment, then
# restore. Usage: cgi-live.sh DIR
D=$1
# A running program keeps its bind mount busy: stop the service first.
restore() { /etc/init.d/uhttpd stop; sleep 1; umount /usr/libexec/cgi-io 2>/dev/null; umount /usr/sbin/uhttpd 2>/dev/null; }
trap 'restore; /etc/init.d/uhttpd restart' EXIT INT TERM HUP
probe() {
	sleep 2; p=$(pidof uhttpd)
	for u in http://127.0.0.1/ https://127.0.0.1/ https://127.0.0.1/cgi-bin/luci/ https://127.0.0.1/luci-static/resources/ui.js; do
		echo "$1 $u $(uclient-fetch --no-check-certificate -qO- $u 2>/dev/null | sha256sum | cut -c1-12)"
	done
	echo "$1 server exe=$(sha256sum < /proc/$p/exe | cut -c1-12) $(grep -E 'VmRSS|RssAnon' /proc/$p/status | tr -s '\t \n' ' ')"
}
/etc/init.d/uhttpd restart; probe C
mount --bind $D/httpd-rs /usr/sbin/uhttpd && mount --bind $D/httpd-rs /usr/libexec/cgi-io && /etc/init.d/uhttpd restart; probe R
restore; /etc/init.d/uhttpd restart; probe C; trap - EXIT
mount | grep -cE 'uhttpd|cgi-io'; cmp /usr/sbin/uhttpd /rom/usr/sbin/uhttpd && cmp /usr/libexec/cgi-io /rom/usr/libexec/cgi-io && echo restored
