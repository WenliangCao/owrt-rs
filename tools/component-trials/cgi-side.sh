#!/bin/sh
# Router half of cgi.py. "start DIR" runs main's httpd next to the live one:
# port 8081 with its own cgi-io, port 8082 with the stock cgi-io. The native
# cgi-io is mounted in a private namespace, so the live LuCI never sees it.
set -eu
D=$2
kills() { for p in $(cat $D/pids 2>/dev/null); do kill $p 2>/dev/null || :; done; rm -f $D/pids; }
case $1 in
start)
	kills; mkdir -p $D/up
	common="-f -h /www -r OpenWrt -x /cgi-bin -u /ubus -t 60 -T 30 -k 20 -A 1 -n 3 -N 100 -R"
	$D/mntns sh -c "mount --bind $D/httpd-rs /usr/libexec/cgi-io && exec $D/httpd-rs $common -p 192.168.1.1:8081" >$D/n.log 2>&1 </dev/null & echo $! >> $D/pids
	$D/httpd-rs $common -p 192.168.1.1:8082 >$D/m.log 2>&1 </dev/null & echo $! >> $D/pids
	s=$(ubus call session create '{"timeout":1800}' | jsonfilter -e @.ubus_rpc_session); echo $s > $D/session
	g() { ubus call session grant "{\"ubus_rpc_session\":\"$s\",\"scope\":\"$1\",\"objects\":$2}"; }
	g cgi-io '[["upload","write"],["download","read"],["backup","read"],["exec","read"]]'
	g file "[[\"$D/up/*\",\"write\"],[\"$D/up/*\",\"read\"],[\"/etc/luci-uploads/*\",\"write\"],[\"/proc/mounts\",\"read\"],[\"/proc/*/mounts\",\"read\"],[\"/dev/mtdblock0\",\"read\"],[\"/etc/openwrt_release\",\"read\"],[\"/etc\",\"read\"],[\"/nope\",\"read\"],[\"/bin/dmesg -r\",\"exec\"],[\"/bin/cat /etc/openwrt_release\",\"exec\"],[\"/bin/ls /nope\",\"exec\"],[\"/bin/ls -ln $D/up\",\"exec\"],[\"/usr/libexec/package-manager-call list-installed\",\"exec\"],[\"/usr/sbin/nft --terse --json list ruleset\",\"exec\"],[\"/bin/nope\",\"exec\"]]"
	sleep 1; echo $s; echo $(pidof uhttpd) $(cat $D/pids) ;;
stop) kills; ubus call session destroy "{\"ubus_rpc_session\":\"$(cat $D/session)\"}"; rm -rf $D/up $D/session ;;
esac
