#!/bin/bash
# Build every Rust program of the preview image from one main checkout with the
# release musl flags used by the field trials. dnsmasq is not built: the
# preview keeps v0.4.1's frozen PGO binary.
#   TOOLCHAIN=.../staging_dir/toolchain-aarch64_cortex-a53_gcc-14.3.0_musl \
#   preview-build.sh SRC OUT     SRC = clean checkout of main, OUT = new dir
# OUT/elf/<name> are the binaries, OUT/build.txt the commit and SHA-256s.
set -euo pipefail
src=$(realpath "$1") out=$(realpath -m "$2"); TOOLCHAIN=$(realpath "${TOOLCHAIN:?OpenWrt aarch64 musl toolchain}")
mkdir -m 700 "$out" "$out/elf"
. ~/.cargo/env
export RUSTUP_TOOLCHAIN=1.100.1 CC_aarch64_unknown_linux_musl=gcc \
	RUSTFLAGS="-Ctarget-feature=+crt-static -Clink-arg=-Wl,-z,max-page-size=4096 -Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro"
cargo -V | grep -q huacnlee
[ -z "$(git -C "$src" status --porcelain)" ]
git -C "$src" rev-parse HEAD > "$out/build.txt"
# component  binary  features
while read -r comp bin feat; do
	set -- --release --locked --bins --target aarch64-unknown-linux-musl --manifest-path "$src/components/$comp/Cargo.toml"
	[ "$feat" = - ] || set -- "$@" --features "$feat"
	echo "$(date -u +%T) $comp $feat"
	# entropy compiles its Jitter RNG C object with the target musl driver:
	# the OpenWrt toolchain of the WED tree (TOOLCHAIN), as the SDK would.
	if [ "$comp" = entropy ]; then
		(cd "$src" && STAGING_DIR=${TOOLCHAIN%/toolchain-*} RUSTC_LINKER=$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-gcc CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-gcc \
			sh tools/cargo.sh build -q "$@") > "$out/$comp.log" 2>&1 || { tail -30 "$out/$comp.log"; exit 1; }
	else
		(cd "$src" && sh tools/cargo.sh build -q "$@") > "$out/$comp.log" 2>&1 || { tail -30 "$out/$comp.log"; exit 1; }
	fi
	install -m 755 "$src/components/$comp/target/aarch64-unknown-linux-musl/release/$bin" "$out/elf/$bin"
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
	--manifest-path components/luci/browser/Cargo.toml) > "$out/luci-browser.log" 2>&1
install -m 644 "$src/components/luci/browser/target/wasm32-unknown-unknown/release/owrt_luci_browser.wasm" "$out/elf/"
echo "$(date -u +%T) done"
