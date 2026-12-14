#!/bin/sh
# Linux host plus AArch64 SDK. The unit tests never call init_module.
set -eu
[ "$#" -eq 2 ] || { echo "usage: $0 SDK_STAGING_DIR QEMU_AARCH64" >&2; exit 2; }
export STAGING_DIR="$1" CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER="$2"
set -- "$STAGING_DIR"/toolchain-*/bin/aarch64-openwrt-linux-musl-gcc
[ "$#" -eq 1 ] && [ -x "$1" ] && [ -x "$CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER" ] || exit 2
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$1"
export CARGO_NET_OFFLINE=true
unset CARGO_BUILD_TARGET
cargo_cmd() { sh tools/cargo.sh "$@"; }
m=components/uci/Cargo.toml
run_tests() {
    label=$1
    shift
    if ! log=$(cargo_cmd test --locked --manifest-path "$m" "$@" -- --test-threads=1); then
        printf '%s\n' "$log" >&2
        exit 1
    fi
    printf '%s\n' "$log"
    case "$label" in
        modules)
            printf '%s\n' "$log" | awk '/^test kmod::.* \.\.\. ok$/ { n++ } END { if (n<10) exit 1 }' ||
                { echo "missing module tests" >&2; exit 1; } ;;
        *) printf '%s\n' "$log" | grep -Eq '^test result: ok\. [1-9][0-9]* passed; 0 failed;' ;;
    esac
}
sh tools/check_abi.sh
for component in platform uci; do
    cargo_cmd fmt --manifest-path "components/$component/Cargo.toml" --check
    cargo_cmd clippy --locked --manifest-path "components/$component/Cargo.toml" --all-targets -- -D warnings
    cargo_cmd clippy --locked --manifest-path "components/$component/Cargo.toml" --all-targets --all-features -- -D warnings
done
run_tests default
run_tests validation --features validation
run_tests modules --features kmodloader
run_tests modules --all-features
export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
for component in platform uci; do
    cargo_cmd clippy --locked --manifest-path "components/$component/Cargo.toml" --all-targets --all-features -- -D warnings
done
run_tests modules --lib --all-features kmod::
run_tests validation --all-features --test validation
