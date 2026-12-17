#!/bin/sh
# Read-only whole-system and per-process snapshot: ssh openwrt 'sh -s' < perf-snap.sh
# Two snapshots bracket a window; perf-analyze.py turns them into CPU and
# memory per component. Prints names and counters only, no addresses.
echo "time $(date +%s)"
echo "uptime $(cut -d' ' -f1 /proc/uptime)"
echo "boot $(cat /proc/sys/kernel/random/boot_id)"
echo "version $(jsonfilter -i /usr/share/owrt-control-plane/release.json -e @.version 2>/dev/null)"
echo "clk_tck 100"
grep -E '^(cpu |cpu0|cpu1|ctxt|intr|processes|procs_running)' /proc/stat | cut -d' ' -f1-12 | sed 's/^intr \([0-9]*\).*/intr \1/'
grep -E '^(MemTotal|MemFree|MemAvailable|Buffers|Cached|Shmem|Slab|SReclaimable|SUnreclaim|KernelStack|PageTables|AnonPages|Mapped|VmallocUsed):' /proc/meminfo | tr -s ' ' | sed 's/^/mem /'
for i in lan wan wan6; do
	echo "if $i $(ifstatus $i 2>/dev/null | jsonfilter -e @.up -e @.uptime 2>/dev/null | tr '\n' ' ')"
done
df -k /overlay 2>/dev/null | tail -1 | awk '{print "overlay_kb", $2, $3, $4}'
# p PID NAME EXE utime stime cutime cstime starttime threads rss_kb anon_kb file_kb
# (this kernel has no smaps_rollup; RssAnon is the process's own memory)
for d in /proc/[0-9]*; do
	[ -r $d/stat ] || continue
	s=$(cat $d/stat 2>/dev/null) || continue
	name=${s#*(}; name=${name%%)*}; rest=${s##*) }
	set -- $rest
	exe=$(readlink $d/exe 2>/dev/null); exe=${exe##*/}
	m=$(awk '/^VmRSS:/ {r=$2} /^RssAnon:/ {a=$2} /^RssFile:/ {f=$2} END {print r+0, a+0, f+0}' $d/status 2>/dev/null)
	echo "p ${d#/proc/} $name ${exe:--} ${12} ${13} ${14} ${15} ${20} ${18} ${m:-0 0 0}"
done
