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
sh tools/check_abi.sh
for component in platform ubus uci procd; do
    m=components/$component/Cargo.toml
    cargo_cmd fmt --manifest-path "$m" --check
    cargo_cmd clippy --locked --all-targets --manifest-path "$m" -- -D warnings
    cargo_cmd clippy --locked --all-features --all-targets --manifest-path "$m" -- -D warnings
done
cargo_cmd test --locked --manifest-path components/uci/Cargo.toml -- --test-threads=1
cargo_cmd test --locked --manifest-path components/uci/Cargo.toml --all-features -- --test-threads=1
boundary_tests() {
    cargo_cmd test --locked --manifest-path components/platform/Cargo.toml --lib text::
    cargo_cmd test --locked --manifest-path components/ubus/Cargo.toml --lib service::
    cargo_cmd test --locked --manifest-path components/procd/Cargo.toml --lib service::
}
boundary_tests
export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
for component in platform ubus uci procd; do
    cargo_cmd clippy --locked --manifest-path "components/$component/Cargo.toml" \
        --all-features --all-targets -- -D warnings
done
cargo_cmd test --locked --manifest-path components/uci/Cargo.toml --all-features --test validation
cargo_cmd test --locked --manifest-path components/uci/Cargo.toml --all-features --lib validate::
boundary_tests
