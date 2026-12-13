#!/bin/sh
# Build an opt-in, offline package only. No package install, activation, daemon
# restart, signing, or modification of the verified input rootfs.
set -eu
umask 022
repo=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
cd "$repo"
: "${SDK:?set SDK to the verified Filogic SDK staging_dir}"
: "${STOCK_ROOT:?set STOCK_ROOT to an unpacked, verified v0.4.1 release rootfs}"
: "${1:?usage: build.sh ABSOLUTE_OUTPUT_DIRECTORY}"
case "$1" in /*) out=$1 ;; *) echo "Output path must be absolute" >&2; exit 2 ;; esac
export STAGING_DIR_HOST=${STAGING_DIR_HOST:-$SDK/host}
apk="$STAGING_DIR_HOST/bin/apk"
stock="$STOCK_ROOT/usr/sbin/odhcp6c"
pin=efab1718a2b4038d1e2d9b150bec9c8ebc9df29d4af423e956a24530e06893f2
version='2026.06.27~10a52220-r3'
name=owrt-native-odhcp6c
package=$name-0.1.0-r1.apk
[ -f "$stock" ] && [ ! -L "$stock" ] || exit 1
printf '%s  %s\n' "$pin" "$stock" | sha256sum -c -
"$apk" --no-network --no-cache --root "$STOCK_ROOT" query --installed \
    --fields name,version --format json odhcp6c | \
    python3 -c 'import json,sys; sys.exit(json.load(sys.stdin) != [{"name":"odhcp6c","version":sys.argv[1]}])' "$version"
set -- "$SDK"/toolchain-aarch64_*/bin/aarch64-openwrt-linux-musl-gcc
[ "$#" = 1 ] && [ -x "$1" ] || { echo "Expected exactly one SDK compiler" >&2; exit 1; }
export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$1"
export STAGING_DIR="$SDK"
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git show -s --format=%ct HEAD)}
cargo_home=${CARGO_HOME:-$HOME/.cargo}
export RUSTFLAGS="-Dwarnings --remap-path-prefix=$repo=/build --remap-path-prefix=$cargo_home=/cargo -Clink-arg=-fuse-ld=bfd -Clink-arg=-Wl,-z,max-page-size=4096 -Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro -Clink-arg=-Wl,-z,pack-relative-relocs"
mkdir -p "$out"
work=$(mktemp -d "$out/.package.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
SDK="$SDK" sh tools/check_abi.sh
sh tools/cargo.sh build --locked --release --message-format=json-render-diagnostics \
    --manifest-path components/odhcp6c/Cargo.toml > "$work/build"
exe=$(python3 -c '
import json, sys
exe, = [a["executable"] for a in map(json.loads,sys.stdin)
        if a.get("executable") and a["target"]["name"] == "odhcp6c-rs"]
print(exe)' < "$work/build")
LC_ALL=C readelf -h "$exe" | grep -q 'Machine:.*AArch64'
LC_ALL=C readelf -l "$exe" > "$work/program"
if grep -q INTERP "$work/program"; then echo "Static target required" >&2; exit 1; fi
rust=$(sha256sum "$exe" | cut -d' ' -f1)
files="$work/files"
install -Dm755 "$exe" "$files/usr/libexec/owrt-odhcp6c/native"
install -Dm755 "$stock" "$files/usr/libexec/owrt-odhcp6c/stock"
mkdir -p "$files/usr/sbin"
sed "s/@STOCK@/$pin/g;s/@RUST@/$rust/g" packaging/odhcp6c/select.in > "$files/usr/sbin/owrt-select-odhcp6c"
chmod 755 "$files/usr/sbin/owrt-select-odhcp6c"
mkdir -p "$files/lib/apk/packages"
printf '%s\n' /usr/libexec/owrt-odhcp6c/native /usr/libexec/owrt-odhcp6c/stock /usr/sbin/owrt-select-odhcp6c > "$files/lib/apk/packages/$name.list"
find "$files" -exec touch -d "@$SOURCE_DATE_EPOCH" {} +
# Like OpenWrt's package build, publish root-owned metadata without requiring
# the whole Rust toolchain, sources or destination to be owned by root.
"$STAGING_DIR_HOST/bin/fakeroot" -- "$apk" mkpkg --files "$files" --output "$work/$package" \
    --info "name:$name" --info version:0.1.0-r1 --info arch:aarch64_cortex-a53 \
    --info "description:Native DHCPv6 and router-discovery client with pinned fallback" \
    --info license:GPL-2.0-only --info "origin:$name" --info url:https://github.com/WenliangCao/owrt-rs \
    --info "depends:odhcp6c=$version"
mv "$work/$package" "$out/$package"
sha256sum "$out/$package"
printf '%s  %s\n' "$rust" /usr/libexec/owrt-odhcp6c/native
