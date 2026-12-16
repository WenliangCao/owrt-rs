#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
cat > "$tmp/main.rs" <<RS
#![deny(unsafe_op_in_unsafe_fn)]
type Ptr = *mut core::ffi::c_void;
#[path = "$here/../src/rx.rs"]
mod rx;
RS
rustc --edition=2024 --test -Dwarnings "$tmp/main.rs" -o "$tmp/rx-test"
"$tmp/rx-test"
