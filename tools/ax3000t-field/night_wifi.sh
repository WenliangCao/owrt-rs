#!/bin/sh
set -eu
# Run on Oracle from the pinned source directory, with an unused output path.
python3 -B tools/wireless/check.py "$1" --generate-only --out "$2"
export OWRT_WIFI_ROOT="$1" OWRT_WIFI_CASES="$2"
cargo -V | grep -F huacnlee/cargo
cargo test --locked --manifest-path components/netifd/Cargo.toml --all-features --bin netifd-rs wifi::tests::oracle -- --exact --ignored --nocapture
