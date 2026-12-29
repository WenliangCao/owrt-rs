#!/bin/bash
# Build every Rust program of the v0.5 image (except dnsmasq: dnsmasq-pgo.sh)
# from one clean checkout, natively on aarch64, with the release musl flags
# the field trials used.
#   TOOLCHAIN=.../staging_dir/toolchain-aarch64_cortex-a53_gcc-14.3.0_musl \
#   programs.sh SRC OUT     SRC = clean checkout, OUT = new directory
# OUT/elf/<name> are the binaries, OUT/build.txt the commit and SHA-256s.
set -euo pipefail
src=$(realpath "$1") out=$(realpath -m "$2"); TOOLCHAIN=$(realpath "${TOOLCHAIN:?OpenWrt aarch64 musl toolchain}")
[ "$(uname -m)" = aarch64 ]
mkdir -m 700 "$out" "$out/elf"
export RUSTUP_TOOLCHAIN=1.100.1 CC_aarch64_unknown_linux_musl=gcc \
	RUSTFLAGS="-Ctarget-feature=+crt-static -Clink-arg=-Wl,-z,max-page-size=4096 -Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro"
cargo -V | grep -q huacnlee
[ -z "$(git -C "$src" status --porcelain)" ]
git -C "$src" rev-parse HEAD > "$out/build.txt"
# Print the path of executable BIN from a cargo --message-format=json stream.
exe() { python3 -c 'import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["target"]["name"] == sys.argv[1]:
        print(m["executable"])' "$1" | tail -n 1; }
# component  binary  features
while read -r comp bin feat; do
	set -- --release --locked --bins --target aarch64-unknown-linux-musl --message-format=json-render-diagnostics \
		--manifest-path "$src/components/$comp/Cargo.toml"
	if [[ ${OWRT_KERNEL_BASE:-25.12.6} == 25.12.7 && ( $comp == luci || $comp == rpcd ) ]]; then feat=openwrt-25-12-7; fi
	[ "$feat" = - ] || set -- "$@" --features "$feat"
	echo "$(date -u +%T) $comp $feat"
	# entropy compiles its Jitter RNG C object with the target musl driver,
	# as the SDK would.
	if [ "$comp" = entropy ]; then
		(cd "$src" && STAGING_DIR=${TOOLCHAIN%/toolchain-*} RUSTC_LINKER=$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-gcc CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-gcc \
			sh tools/cargo.sh build -q "$@") > "$out/$comp.json" 2> "$out/$comp.log" || { tail -30 "$out/$comp.log"; exit 1; }
	else
		(cd "$src" && sh tools/cargo.sh build -q "$@") > "$out/$comp.json" 2> "$out/$comp.log" || { tail -30 "$out/$comp.log"; exit 1; }
	fi
	path=$(exe "$bin" < "$out/$comp.json"); [ -n "$path" ] || { echo "no $bin in cargo output"; exit 1; }
	install -m 755 "$path" "$out/elf/$bin"
	echo "$(sha256sum "$out/elf/$bin" | cut -c1-64)  $bin  $comp  $feat" >> "$out/build.txt"
done <<'L'
fw4 fw4-rs -
httpd httpd-rs -
logd logd-rs -
netifd netifd-rs wan-events,wireless-native
procd procd-rs -
reload-config reload-config-rs -
uci uci-rs validation,kmodloader
ubusd ubusd-rs -
odhcpd odhcpd-rs -
rpcd rpcd-rs -
system system-rs -
init owrt-init -
luci luci-rs -
fwtool fwtool -
uclient uclient-fetch -
ujail ujail-rs -
udhcpc udhcpc-rs -
odhcp6c odhcp6c-rs -
fstools fstools-rs -
entropy entropy-rs -
L
echo "$(date -u +%T) luci browser"
(cd "$src" && env -u RUSTFLAGS -u CC_aarch64_unknown_linux_musl sh tools/cargo.sh build -q --locked --release --target wasm32-unknown-unknown \
	--message-format=json-render-diagnostics --manifest-path components/luci/browser/Cargo.toml) > "$out/luci-browser.json" 2> "$out/luci-browser.log" ||
	{ tail -30 "$out/luci-browser.log"; exit 1; }
wasm=$(python3 -c 'import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact":
        print("\n".join(f for f in m["filenames"] if f.endswith(".wasm")))' < "$out/luci-browser.json" | tail -n 1)
install -m 644 "$wasm" "$out/elf/owrt_luci_browser.wasm"
echo "$(sha256sum "$out/elf/owrt_luci_browser.wasm" | cut -c1-64)  owrt_luci_browser.wasm  luci/browser  -" >> "$out/build.txt"
rm -f "$out"/*.json
echo "$(date -u +%T) done"
