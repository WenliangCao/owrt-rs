#!/bin/sh
# Read-only WED snapshot on the router: ssh openwrt 'sh -s' < wed-snap.sh
# Identity, switches, memory, CPU, PPE bindings, WED MIBs, Wi-Fi stations
# and kernel alerts. Writes nothing; output stays in private/.
echo "time $(date +%s) up $(cut -d' ' -f1 /proc/uptime)"
echo "boot $(cat /proc/sys/kernel/random/boot_id)"
echo "kernel $(uname -v)"
echo "notes $(sha256sum /sys/kernel/notes | cut -c1-16)"
m=/lib/modules/$(uname -r)
for k in mt76 mt76-connac-lib mt7915e; do echo "ko $k $(sha256sum $m/$k.ko | cut -c1-16)"; done
echo "wed_enable $(cat /sys/module/mt7915e/parameters/wed_enable)"
nft -s list flowtable inet fw4 ft 2>/dev/null | grep -q 'flags offload' && echo "hfo on" || echo "hfo off"
grep -E '^(MemTotal|MemFree|MemAvailable|Cached|Slab|SUnreclaim|AnonPages|Mapped):' /proc/meminfo | tr -s ' '
head -1 /proc/stat
d=/sys/kernel/debug
# Counts only: the entries carry real addresses.
for p in ppe0 ppe1; do
	[ -r $d/$p/entries ] && echo "${p}_entries $(grep -c . $d/$p/entries) bound $(grep -c ' BND ' $d/$p/entries)"
done
for f in txinfo rxinfo; do
	[ -r $d/wed0/$f ] && echo "wed_$f lines $(grep -c . $d/wed0/$f)" && grep -iE 'mib' $d/wed0/$f | tr -s ' \t' ' ' | sed "s/^/wed_$f /"
done
[ -r $d/wed0/memory ] && sed 's/^/wed_memory /' $d/wed0/memory
for i in $(ls /sys/class/net | grep -E '^phy[0-9]-ap[0-9]$'); do
	echo "sta $i $(iw dev $i station dump | grep -c ^Station)"
done
dmesg | awk '/WARNING:|BUG:|Oops:|NETDEV WATCHDOG|page allocation failure|Out of memory|oom-kill|DMA-API:/ ||
	(tolower($0) ~ /mt79|mtk|wed|wdma/ && tolower($0) ~ /reset|timeout|hang|crash|failed|error/) {n++; last=$0}
	END {print "alerts", n+0; if (n) print "last_alert", last}'
