#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
s=$(realpath "${1:?repository}"); out=$(realpath -m "${2:?fresh output}"); mkdir -m700 "$out"; cd "$s"
export CC_aarch64_unknown_linux_musl=gcc CARGO_TARGET_DIR="$out/target"
export RUSTFLAGS='-Ctarget-feature=+crt-static -Clink-arg=-Wl,-z,max-page-size=4096 -Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro'
specs=('httpd httpd-rs' 'uclient uclient-fetch')
case ${3:-https} in
  https) ;;
  wan) specs+=('netifd netifd-rs wan-events,wireless-native' 'ubusd ubusd-rs' 'uci uci-rs validation,kmodloader'
               'udhcpc udhcpc-rs' 'odhcp6c odhcp6c-rs' 'fw4 fw4-rs' 'system system-rs');;
  *) exit 2;;
esac
for pair in "${specs[@]}"; do
    read -r comp bin features <<< "$pair"; args=(); if [[ -n $features ]]; then args=(--features "$features"); fi
    sh tools/cargo.sh build --locked --release --target aarch64-unknown-linux-musl --bin "$bin" "${args[@]}" --manifest-path "components/$comp/Cargo.toml" \
        --message-format json-render-diagnostics >"$out/$bin.json"
    elf=$(python3 -c 'import json,sys; print(next(m["executable"] for l in sys.stdin if (m:=json.loads(l)).get("executable") and m["target"]["name"]==sys.argv[1]))' "$bin" <"$out/$bin.json")
    install -m755 "$elf" "$out/$bin"
done
(cd "$out"; sha256sum httpd-rs uclient-fetch); git rev-parse HEAD
