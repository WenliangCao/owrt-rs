#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
printf 'type Ptr = *mut core::ffi::c_void; #[path = "%s/../src/link.rs"] mod link;\n' "$here" > "$tmp/test.rs"
"${RUSTC:-rustc}" --edition=2024 --test -Dwarnings "$tmp/test.rs" -o "$tmp/test"
"$tmp/test"
