#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
ulimit -c 0
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
"${RUSTC:-rustc}" --edition 2024 -D warnings --test "$here/irq-trace.rs" -o "$tmp/irq"
"$tmp/irq" "$@"

# Optional exact C behavior comparison, using the unedited positive-poll
# function bodies from the pinned OpenWrt-patched Linux mtk_eth_soc.c.
if [ -n "${FE_IRQ_STOCK_C:-}" ]; then
    cat "$here/irq-reference.c" > "$tmp/reference.c"
    awk '
        /^static int mtk_napi_(tx|rx)\(struct napi_struct \*napi, int budget\)$/ { body=1; seen++ }
        body { print }
        body && /^}$/ { body=0 }
        END { if (seen != 2 || body) exit 1 }
    ' "$FE_IRQ_STOCK_C" >> "$tmp/reference.c"
    "${CC:-cc}" -std=c17 -Wall -Wextra -Werror "$tmp/reference.c" -o "$tmp/reference"
    "$tmp/reference" > "$tmp/expected"
    FE_IRQ_EXPECTED="$tmp/expected" "$tmp/irq" --ignored pinned_c_positive_poll_trace
fi
