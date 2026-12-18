#!/bin/sh
# Device A/B of dnsmasq builds on loopback, beside the production instance.
#   DIR holds dnsmasq-<label> ELFs plus static m6a_loadgen and m6a_upstream
#   (tools/dnsmasq/*.c). Nothing outside DIR, 127.0.0.1:15353 and :15354 is used.
#   ssh router 'sh -s DIR ROUNDS SECONDS' < tools/dnsmasq/device_ab.sh
# Each round runs every build through UDP cache hits, UDP misses (forwarded to
# the local fake upstream) and TCP hits, rotating the build order per round.
# One line per run: build, scene, answered queries per second, dnsmasq CPU
# microseconds per query, timeouts/wrong answers, peak RSS in KiB.
# Loopback flows on the test ports are exempted from conntrack for the run
# (temporary nft table owrt_ab): untracked, a miss run creates one entry per
# forwarded query and fills the table that LAN clients share. A run stops if
# the table passes half its limit anyway.
set -eu
dir=$1 rounds=${2:-3} secs=${3:-10}
cd "$dir"
nft add table inet owrt_ab
trap 'nft delete table inet owrt_ab 2>/dev/null; rm -f ab.conf' EXIT
trap 'exit 1' INT TERM HUP PIPE
for hook in output prerouting; do
	nft add chain inet owrt_ab $hook "{ type filter hook $hook priority -300; }"
	for p in udp tcp; do
		nft add rule inet owrt_ab $hook $p dport '{ 15353, 15354 }' notrack
		nft add rule inet owrt_ab $hook $p sport '{ 15353, 15354 }' notrack
	done
done
ct_guard() {
	n=$(cat /proc/sys/net/netfilter/nf_conntrack_count) m=$(cat /proc/sys/net/netfilter/nf_conntrack_max)
	[ $((n * 2)) -lt "$m" ] || { echo "conntrack $n/$m: stopping"; exit 1; }
}
builds=$(ls dnsmasq-* | sed 's/^dnsmasq-//')
hz=100
cat > ab.conf <<C
port=15353
listen-address=127.0.0.1
bind-interfaces
no-resolv
no-hosts
no-poll
server=127.0.0.1#15354
cache-size=1000
user=root
C
cpu() { awk '{print $14 + $15}' "/proc/$1/stat"; }
rss() { awk '/^VmHWM:/ {print $2}' "/proc/$1/status"; }
field() { sed -n "s/.*\"measurement\":{[^}]*\"$1\":\([0-9]*\).*/\1/p" r.json | head -1; }
run() { # BUILD SCENE MODE PROFILE
	./m6a_upstream --port 15354 --output up.json --ready-file up.ready --ttl 3600 >/dev/null 2>&1 &
	up=$!
	"./dnsmasq-$1" -k -C ab.conf >/dev/null 2>&1 &
	dm=$!
	sleep 1
	kill -0 "$dm" || { echo "$1 $2 failed to start"; kill "$up"; return; }
	c0=$(cpu "$dm")
	./m6a_loadgen --mode "$3" --host 127.0.0.1 --port 15353 --clients 8 --duration-seconds "$secs" \
		--warmup-seconds 2 --rate 0 --seed 1 --name-prefix ab.test --profile "$4" --qtype a \
		--cache-names 200 --timeout-ms 1000 --saturation-seconds 0 --output r >/dev/null 2>&1 || true
	c1=$(cpu "$dm"); peak=$(rss "$dm")
	kill "$dm" "$up" 2>/dev/null || true; wait 2>/dev/null || true
	ct_guard
	ok=$(field correct); to=$(field timeout); wr=$(field wrong)
	# CPU covers warmup too; scale per answered query over the whole run.
	all=$(sed -n 's/.*"warmup":{"scheduled":[0-9]*,"sent":[0-9]*,"correct":\([0-9]*\).*/\1/p' r.json | head -1)
	echo "$1 $2 qps=$(( ${ok:-0} / secs )) cpu_us_per_q=$(( (c1 - c0) * (1000000 / hz) / (${ok:-0} + ${all:-0} + 1) )) timeout=${to:-?} wrong=${wr:-?} rss_kb=${peak:-?}"
	rm -f r.json r.latencies.bin r.send-lag.bin r.wire-samples.jsonl up.json up.ready
}
i=0
while [ "$i" -lt "$rounds" ]; do
	order=$builds
	[ $((i % 2)) = 1 ] && order=$(echo "$builds" | sort -r)
	for b in $order; do
		run "$b" udp-hit udp hit
		run "$b" udp-miss udp miss
		run "$b" tcp-hit tcp hit
	done
	i=$((i + 1))
done
