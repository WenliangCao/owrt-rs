#!/bin/sh
# Run from the repository root in an already configured Linux CI environment.
# 'sdk' requires an existing aarch64 musl toolchain and user-mode runner.
set -eu

case ${1:-host} in
    host) test -z "${CARGO_BUILD_TARGET:-}" || { echo "unexpected cross target" >&2; exit 2; } ;;
    sdk) test "${CARGO_BUILD_TARGET:-}" = aarch64-unknown-linux-musl || exit 2 ;;
    *) echo "usage: sh tools/concurrency/check.sh [host|sdk]" >&2; exit 2 ;;
esac
cargo -V | grep -F huacnlee/cargo
rustc -V
python3 -B tools/concurrency/schedules.py

check() {
    minimum=$1
    crate=$2
    shift 2
    log=$(cargo test --locked --offline -j 1 --manifest-path "$crate/Cargo.toml" "$@" --test-threads=1) || {
        printf '%s\n' "$log" >&2
        exit 1
    }
    printf '%s\n' "$log"
    passed=$(printf '%s\n' "$log" | awk '/^test result: ok\./ { n += $4 } END { print n+0 }')
    test "$passed" -ge "$minimum" || { echo "missing cases in $crate" >&2; exit 1; }
}

check 3 components/dnsmasq --bin dnsmasq-rs -- signal_wake_
check 3 components/httpd --bin httpd-rs -- connection_tests::cancelled connection_tests::freeing connection_tests::a_full
if test "${1:-host}" = sdk; then
    check 3 components/rpcd --bin rpcd-rs -- procwait::
    check 11 components/uci --lib -- file::read_tests::locked_stream parse::tests::
    exit 0
fi
check 7 components/rpcd --bin rpcd-rs -- procwait:: file::tests::descendant_holding file::tests::output_and_exit file::tests::output_over_the_cap file::tests::output_just_under
check 57 components/uci --
check 4 tools/owrt-tools -- util::process_tests::timed_run
check 1 tools/benchmark --bin owrt-benchmark -- tests::paced_launch
