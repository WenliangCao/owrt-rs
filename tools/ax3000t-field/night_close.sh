#!/bin/sh
# Post-X4, run once through the private controller after night_gate.sh.
set -eu
[ "${1-}" = --approved ] || exit 2
id=$(pidof logd)
tr '\0' '\n' <"/proc/$id/cmdline" | awk '/^-S$/{getline; if ($0 ~ /^[0-9]+$/) print "ring_KiB",$0}'
grep -E '^(RssAnon|VmHWM|VmSize):' "/proc/$id/status"
grep -E '^(MemFree|MemAvailable|Buffers|Cached|Active|Inactive|AnonPages|Mapped|Shmem|KReclaimable|SReclaimable|SUnreclaim|Slab|KernelStack|PageTables|VmallocUsed|Unevictable|CmaFree|Percpu):' /proc/meminfo
cat /proc/buddyinfo
wc -l </tmp/dhcp.leases
# Return only aggregate counts, including the management observer's class.
logread | awk '{
 n++;bytes+=length($0)
 if(/dropbear\[/){ssh++;sshlen+=length($0)}
 if(/udhcpc: lease of .* obtained/)lease++
 if(/udhcpc: sending renew/)renew++
 if(/Netlink.*overflow|netlink.*overflow/)over++
}END{print "lines bytes ssh sshbytes lease renew overflow",n,bytes,ssh+0,sshlen+0,lease+0,renew+0,over+0}'
grep -E '^(RssAnon|VmHWM|VmSize):' "/proc/$id/status"
