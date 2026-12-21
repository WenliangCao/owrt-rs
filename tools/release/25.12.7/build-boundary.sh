#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
s=$(realpath "${1:?git checkout}"); out=$(realpath -m "${2:?new output}")
mkdir -m 755 "$out"; cd "$s"
export CC_aarch64_unknown_linux_musl=gcc
export RUSTFLAGS="-Ctarget-feature=+crt-static -Clink-arg=-Wl,-z,max-page-size=4096 -Clink-arg=-Wl,-z,now -Clink-arg=-Wl,-z,relro"
git rev-parse HEAD >"$out/source.txt"
for name in uci ubusd; do
    features=(); if [[ $name == uci ]]; then features=(--features validation,kmodloader); fi
    sh tools/cargo.sh build --locked --release --target aarch64-unknown-linux-musl --bin "$name-rs" \
      "${features[@]}" --manifest-path "components/$name/Cargo.toml" --message-format json-render-diagnostics >"$out/$name.json"
    elf=$(python3 -c 'import json,sys; print(next(m["executable"] for l in sys.stdin if (m:=json.loads(l)).get("executable")))' <"$out/$name.json")
    install -m755 "$elf" "$out/$name"
done
(cd "$out"; sha256sum uci ubusd)
