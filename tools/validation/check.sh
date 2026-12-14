#!/bin/sh
# Linux CI/Oracle; arguments: SDK staging_dir, qemu-aarch64.
set -eu
[ "$#" -eq 2 ] || { echo "usage: $0 SDK_STAGING_DIR QEMU_AARCH64" >&2; exit 2; }
export STAGING_DIR="$1" CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER="$2"
set -- "$STAGING_DIR"/toolchain-*/bin/aarch64-openwrt-linux-musl-gcc
[ "$#" -eq 1 ] && [ -x "$1" ] && [ -x "$CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER" ] || exit 2
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$1"
export CARGO_NET_OFFLINE=true
unset CARGO_BUILD_TARGET
cargo_cmd() { sh tools/cargo.sh "$@"; }
# A stale filter also returns status 0. Require a non-empty run and at
# least the coverage that this lane owns, without freezing old suite sizes.
tests() {
    floor=$1
    shift
    if ! log=$(cargo_cmd test --locked "$@"); then
        printf '%s\n' "$log" >&2
        exit 1
    fi
    printf '%s\n' "$log"
    printf '%s\n' "$log" | awk -v floor="$floor" '
        /^test result: ok\. [0-9]+ passed; 0 failed;/ { passed += $4 }
        END { if (passed < floor) exit 1 }
    ' || { echo "missing tests: expected at least $floor passes: $*" >&2; exit 1; }
}
sh tools/check_abi.sh
for component in platform ubus uci procd; do
    m=components/$component/Cargo.toml
    cargo_cmd fmt --manifest-path "$m" --check
    cargo_cmd clippy --locked --all-targets --manifest-path "$m" -- -D warnings
    cargo_cmd clippy --locked --all-features --all-targets --manifest-path "$m" -- -D warnings
done
tests 1 --manifest-path components/uci/Cargo.toml -- --test-threads=1
tests 15 --manifest-path components/uci/Cargo.toml --all-features -- --test-threads=1
boundary_tests() {
    tests 1 --manifest-path components/platform/Cargo.toml --lib text::
    tests 3 --manifest-path components/ubus/Cargo.toml --lib service::
    tests 4 --manifest-path components/procd/Cargo.toml --lib service::
}
boundary_tests
export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
for component in platform ubus uci procd; do
    cargo_cmd clippy --locked --manifest-path "components/$component/Cargo.toml" \
        --all-features --all-targets -- -D warnings
done
tests 10 --manifest-path components/uci/Cargo.toml --all-features --test validation
tests 5 --manifest-path components/uci/Cargo.toml --all-features --lib validate::
boundary_tests
