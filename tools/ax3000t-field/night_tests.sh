#!/bin/sh
set -eu
[ "$(uname -sm)" = 'Linux aarch64' ]
[ -z "${CARGO_TARGET_DIR-}" ]
mkdir ../tests
failed=0
for c in odhcp6c udhcpc netifd ubus ubusd procd odhcpd logd fw4 uci reload-config rpcd httpd platform dnsmasq; do
    set --
    if [ "$c" = netifd ]; then set -- --features wan-events; fi
    cargo -V | grep -F huacnlee/cargo
    if [ "$c" = dnsmasq ]; then
        export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER="sudo -n sh $PWD/tools/dnsmasq/run_isolated.sh"
        set -- --lib --bin dnsmasq-rs --tests
    fi
    rc=0
    cargo test --locked --manifest-path "components/$c/Cargo.toml" "$@" >"../tests/$c" 2>&1 || rc=$?
    if [ "$rc" != 0 ]; then failed=1; fi
    echo "$c $rc"
    grep '^test result:' "../tests/$c" || true
done
exit "$failed"
