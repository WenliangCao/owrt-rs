#!/bin/sh
# Run inside a new archive of M on oracle. Research only.
set -eu
[ "$(uname -sm)" = 'Linux aarch64' ]
[ -z "${CARGO_TARGET_DIR-}" ]
mkdir ../bin
export CC_aarch64_unknown_linux_musl=gcc
for c in netifd odhcp6c udhcpc ubusd logd odhcpd procd uci reload-config rpcd fw4 httpd dnsmasq netifd; do
    set -- --bins
    if [ "$c" = dnsmasq ]; then set -- --bin dnsmasq-rs; fi
    dest=../bin
    if [ "$c" = netifd ] && [ -f ../bin/netifd-rs ]; then
        set -- --bins --features wan-events
        mkdir ../events
        dest=../events
    fi
    cargo -V | grep -F huacnlee/cargo
    cargo build --locked --release --target aarch64-unknown-linux-musl --manifest-path components/$c/Cargo.toml "$@"
    find components/$c/target/aarch64-unknown-linux-musl/release -maxdepth 1 -type f -perm -111 -exec cp '{}' "$dest/" \;
done
cp ../bin/reload-config-rs ../bin/reload_config_rs
sha256sum ../bin/* ../events/*
