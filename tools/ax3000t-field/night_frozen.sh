#!/bin/sh
set -eu
[ "$(uname -sm)" = 'Linux aarch64' ]
[ -z "${CARGO_TARGET_DIR-}" ]
mkdir frozen
git -C "$1" archive ec224265325e0a8af81d5aa6f82cb2d35274b26c | tar xf - -C frozen
cd frozen
export CC_aarch64_unknown_linux_musl=gcc
cargo -V | grep -F huacnlee/cargo
cargo build --locked --release --target aarch64-unknown-linux-musl --manifest-path components/dnsmasq/Cargo.toml --bin dnsmasq-rs
cp components/dnsmasq/target/aarch64-unknown-linux-musl/release/dnsmasq-rs ../lab/bin/frozen
sha256sum ../lab/bin/frozen
