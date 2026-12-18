#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
cat >"$scratch/test.rs" <<RS
#![deny(unsafe_op_in_unsafe_fn)]
type Ptr = *mut core::ffi::c_void;
#[path = "$here/../src/stats.rs"]
mod stats;
#[path = "$here/stats-eee-fixture.rs"]
mod eee_fixture;
RS
rustc --edition=2024 -D warnings --test "$scratch/test.rs" -o "$scratch/check"
"$scratch/check"
if [[ $# == 1 ]]; then
    python3 "$here/stats-reference.py" "$1" >"$scratch/reference.c"
    "${CC:-cc}" -std=c17 -Wall -Wextra -Werror "$scratch/reference.c" -o "$scratch/reference"
    "$scratch/reference" >"$scratch/reference.out"
    "$scratch/check" --ignored --nocapture --test-threads=1 stats_reference_replay |
        sed -n -e 's/^test stats::stats_reference_replay \.\.\. //p; t' \
               -e '/^[0-9a-f].* | /{p;b;}' -e '/^[-0-9][0-9]* [0-9]/p' >"$scratch/rust.out"
    diff -u "$scratch/reference.out" "$scratch/rust.out"
    echo "matched 4 C counter drain traces and 16 C LRO capacity cases"
fi
