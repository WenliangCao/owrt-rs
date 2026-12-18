#!/bin/bash
# dnsmasq for the v0.5 image: profile-guided, like v0.4.1's frozen build, but
# from the current source and trained, built and used in one place (the
# release job), so the profile matches the symbols it is applied to.
#   dnsmasq-pgo.sh build plain|generate|use SRC OUT [PROFILE]
#       OUT/dnsmasq-rs; generate writes raw profiles under PROFILE (a dir),
#       use reads PROFILE (merged .profdata).
#   dnsmasq-pgo.sh train SRC ELF RAW       (root) run the training scenes of
#       docs/reviews/v041-dnsmasq-pgo/plan.json against the generate ELF in a
#       private loopback-only network namespace; raw profiles go to RAW.
#   dnsmasq-pgo.sh merge RAW OUT.profdata
set -euo pipefail
export LC_ALL=C RUSTUP_TOOLCHAIN=1.100.1
cmd=${1:?build, train or merge}; shift
flags="-Ctarget-feature=+crt-static -Crelocation-model=pie -Cforce-unwind-tables=no -Clink-arg=-Wl,-z,max-page-size=4096 -Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro"
case $cmd in
build)
	mode=$1 src=$(realpath "$2") out=$(realpath -m "$3") prof=${4:-}
	[ "$(uname -m)" = aarch64 ]
	cargo -V | grep -q huacnlee
	case $mode in
	plain) ;;
	generate) mkdir -p "$prof"; flags="$flags -Cprofile-generate=$(realpath "$prof")" ;;
	use) flags="$flags -Cprofile-use=$(realpath "$prof")" ;;
	*) echo "mode: plain, generate or use" >&2; exit 2 ;;
	esac
	mkdir -p "$out"
	# v0.4.1's wrapper turns rustc's -static link into -static-pie.
	(cd "$src" && CC_aarch64_unknown_linux_musl=gcc DNSMASQ_STATIC_PIE_CC=$(command -v gcc) \
		CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=$src/packaging/openwrt/owrt-dnsmasq/static-pie-linker.sh \
		RUSTFLAGS="$flags" sh tools/cargo.sh build -q --release --locked \
		--bin dnsmasq-rs --target aarch64-unknown-linux-musl --message-format=json-render-diagnostics \
		--manifest-path components/dnsmasq/Cargo.toml) > "$out/cargo.json" 2> "$out/cargo.log" || { tail -30 "$out/cargo.log"; exit 1; }
	exe=$(python3 -c 'import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["target"]["name"] == "dnsmasq-rs":
        print(m["executable"])' < "$out/cargo.json" | tail -n 1)
	install -m 755 "$exe" "$out/dnsmasq-rs"; rm "$out/cargo.json"
	# e_type 3: static-pie, as v0.4.1's dnsmasq.
	[ "$(od -An -tx2 -j16 -N2 "$out/dnsmasq-rs" | tr -d ' ')" = 0003 ]
	"$out/dnsmasq-rs" --version | head -n 1
	sha256sum "$out/dnsmasq-rs"
	;;
train)
	src=$(realpath "$1") elf=$(realpath "$2") raw=$(realpath -m "$3")
	[ "$(id -u)" = 0 ]
	if [ "${OWRT_PGO_NETNS:-}" != 1 ]; then
		exec env OWRT_PGO_NETNS=1 unshare --net -- "$0" train "$src" "$elf" "$raw"
	fi
	ip link set lo up
	work=$(mktemp -d /tmp/dnsmasq-pgo.XXXXXX)
	trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf "$work"' EXIT
	for t in m6a_loadgen m6a_upstream device_perf_lifecycle; do
		gcc -O2 -std=gnu11 -o "$work/$t" "$src/tools/dnsmasq/$t.c" -lm
	done
	mkdir -p "$raw"
	export LLVM_PROFILE_FILE="$raw/%p-%m.profraw"
	# label mode profile rate warm seconds dhcp_clients, as plan.json
	while read -r label mode profile rate warm seconds dhcp; do
		out=$work/$label; mkdir "$out"
		echo "$(date -u +%T) $label"
		case $mode in life-*)
			"$work/device_perf_lifecycle" "${mode#life-}" "$elf" "$out" "$profile" "$warm" "$seconds" "$rate" > "$out/lifecycle.jsonl"
			continue ;;
		esac
		cat > "$out/config" <<C
no-hosts
no-resolv
no-poll
user=root
group=root
interface=lo
bind-interfaces
listen-address=127.0.0.1
port=15353
cache-size=1000
edns-packet-max=1232
dns-forward-max=150
server=127.0.0.1#15354
host-record=ready.device-perf.test,192.0.2.1
pid-file=$out/dnsmasq.pid
log-facility=$out/daemon.log
C
		if [ "$mode" = dhcp ]; then
			cat >> "$out/config" <<C
no-ping
dhcp-authoritative
dhcp-range=127.0.0.10,127.0.0.$((9 + dhcp)),255.0.0.0,127.255.255.255,12h
dhcp-lease-max=$dhcp
dhcp-leasefile=$out/leases
domain=device-perf.test
C
			i=0
			while [ "$i" -lt "$dhcp" ]; do
				printf 'dhcp-host=02:00:00:6a:00:%02x,127.0.0.%s,lease%03d\n' "$i" "$((i + 10))" "$i" >> "$out/config"
				i=$((i + 1))
			done
		fi
		"$work/m6a_upstream" --port 15354 --delay-us 1000 --ttl 120 --output "$out/upstream.json" \
			--ready-file "$out/upstream.ready" > /dev/null 2>&1 &
		up=$!
		i=0; while [ ! -f "$out/upstream.ready" ]; do [ $i -lt 50 ]; sleep 0.1; i=$((i + 1)); done
		"$elf" --keep-in-foreground --conf-file="$out/config" > /dev/null 2>&1 &
		dm=$!
		sleep 1; kill -0 "$dm"
		if [ "$mode" != dhcp ] && [ "$profile" != miss ]; then
			"$work/m6a_loadgen" --mode udp --host 127.0.0.1 --port 15353 --clients 32 --duration-seconds 5 --warmup-seconds 0 \
				--rate 200 --seed 0x293001 --name-prefix m6a.test --profile hit --qtype aaaa30 --cache-names 800 \
				--timeout-ms 1000 --output "$out/prewarm" > /dev/null
		fi
		clients=32 port=15353 extra=
		[ "$mode" != tcp ] || clients=8
		if [ "$mode" = dhcp ]; then
			clients=$dhcp port=67 extra="--client-port 68 --interface lo --dhcp-first-address 127.0.0.10 --dhcp-renew-only"
		fi
		# shellcheck disable=SC2086
		"$work/m6a_loadgen" --mode "$mode" --host 127.0.0.1 --port "$port" --clients "$clients" --duration-seconds "$seconds" \
			--warmup-seconds "$warm" --rate "$rate" --seed 0x293001 --name-prefix m6a.test --profile "$profile" --qtype aaaa30 \
			--cache-names 800 --timeout-ms 1000 --output "$out/client" $extra > /dev/null
		python3 -c 'import json, sys; m = json.load(open(sys.argv[1]))["measurement"]
print("   correct", m["correct"], "timeout", m["timeout"], "wrong", m["wrong"])' "$out/client.json" 2>/dev/null || true
		kill -TERM "$dm"; wait "$dm" || true
		kill -TERM "$up"; wait "$up" || true
	done <<'S'
udp-hit udp hit 200 5 20 150
udp-miss udp miss 200 5 20 150
udp-mixed udp mixed 200 5 20 150
tcp-hit tcp hit 200 5 20 150
tcp-miss tcp miss 200 5 20 150
dhcp-home6 dhcp hit 100 5 20 6
dhcp dhcp hit 100 5 20 150
startup-small life-startup 7 6 20 1000 150
config-small life-config 7 6 20 1000 150
hup-small life-hup 7 6 20 1000 150
hup-large life-hup 999 150 20 1000 150
S
	ls "$raw" | wc -l
	;;
merge)
	raw=$(realpath "$1") out=$(realpath -m "$2")
	profdata=$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin/llvm-profdata
	"$profdata" merge -o "$out" "$raw"/*.profraw
	"$profdata" show "$out" | tail -n 3
	sha256sum "$out"
	;;
*) echo "usage: build | train | merge" >&2; exit 2 ;;
esac
