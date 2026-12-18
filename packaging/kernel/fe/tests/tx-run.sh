#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -f -- "$tmp/tx-test" "$tmp/ref.c" "$tmp/ref.o"; rmdir -- "$tmp"' EXIT
if [ "$#" -gt 0 ]; then
    python3 "$here/tx-reference.py" "$1" > "$tmp/ref.c"
    "${CC:-cc}" -O2 -Wall -Wextra -Wno-maybe-uninitialized -c "$tmp/ref.c" -o "$tmp/ref.o"
    set -- --cfg fe_tx_reference -C "link-arg=$tmp/ref.o"
fi
"${RUSTC:-rustc}" --edition=2024 --test -Dwarnings "$@" "$here/tx-test.rs" -o "$tmp/tx-test"
"$tmp/tx-test"
