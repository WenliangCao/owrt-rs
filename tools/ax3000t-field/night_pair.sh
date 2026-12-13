#!/bin/sh
set -eu
[ "$(uname -sm)" = 'Linux aarch64' ]
[ -z "${CARGO_TARGET_DIR-}" ]
export CC_aarch64_unknown_linux_musl=gcc
for name in before28 after28; do
    ref=77bd3de0a4398400b0d649ab144c697dc8e8c7b7
    if [ "$name" = after28 ]; then ref=f8b886f8a34421997fbf03138969d5a194caacb0; fi
    echo "$ref"
    mkdir "$name"
    tar xzf "$ref.tgz" -C "$name"
    (cd "$name"
     cargo -V | grep -F huacnlee/cargo
     cargo build --locked --release --target aarch64-unknown-linux-musl --manifest-path components/netifd/Cargo.toml --bin netifd-rs
     cp components/netifd/target/aarch64-unknown-linux-musl/release/netifd-rs "../lab/bin/$name")
    sha256sum "lab/bin/$name"
done
