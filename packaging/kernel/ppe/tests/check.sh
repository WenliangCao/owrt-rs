#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
unset PPE_SCREEN
here=$(cd "$(dirname "$0")" && pwd)
sh "$here/../../../../tools/toolchain_identity.sh"
rustfmt --edition=2024 --check "$here/../src/lib.rs"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
clippy-driver --edition=2024 --crate-name=mtk_ppe_rs --crate-type=lib --emit=metadata \
    -Dwarnings "$here/../src/lib.rs" -o "$out/check.rmeta"
"$here/reference.sh" "${1:?linux source archive}" "${2:?OpenWrt archive}" "$out/reference"
"$here/objects.sh" "$out/reference"
"$here/linux/run.sh" "$out/reference"
