#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
"${RUSTC:-rustc}" --edition 2024 -D warnings --test "$here/control-fault.rs" -o "$tmp/control"
"$tmp/control" "$@"
