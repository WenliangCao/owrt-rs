#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
linux=${1:?usage: run.sh path/to/patched/linux-6.12.112}
work=$(mktemp -d "${TMPDIR:-/tmp}/ppe-hw-diff.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
python3 "$here/extract.py" "$linux" "$work"
mkdir -p "$work/linux" "$work/ppe_rs"
touch "$work/linux/iopoll.h" "$work/linux/platform_device.h"
cp -r "$here/../../hw" "$work/ppe_rs/"
cp "$here/kernel.h" "$work/mtk_eth_soc.h"
cp "$here/replay.c" "$work/"
cd "$work"
printf '#![no_std]\n#[path = "ppe_rs/hw/mod.rs"] mod hw;\n' > lib.rs
cargo -V | grep -F huacnlee/cargo
rustc --edition=2024 --crate-type=lib --emit=obj -Dwarnings -Cpanic=abort -Copt-level=2 lib.rs -o hw.o
cc -std=gnu11 -I. -g -O2 -Wall -Wextra -Werror -Wno-sign-compare -Wno-unused-parameter \
   -fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer \
   replay.c hw.o -o replay
./replay
