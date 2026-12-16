#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
ulimit -c 0
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
# Import the unchanged implementation and append one test-only accessor for
# the private warm_reset routine. The complete worker need not be linked.
cp "$here/../src/hw.rs" "$tmp/hw.rs"
cat >> "$tmp/hw.rs" <<'RS'
#[cfg(test)]
pub(crate) fn test_warm_reset(e: &Engine<'_>) -> Result<(), i32> { warm_reset(e) }
RS
cp "$here/hw-activation.rs" "$tmp/test.rs"
"${RUSTC:-rustc}" --edition 2024 -D warnings --test "$tmp/test.rs" -o "$tmp/hw"
"$tmp/hw" "$@"
