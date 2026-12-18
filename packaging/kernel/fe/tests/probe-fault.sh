#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
"${RUSTC:-rustc}" --edition=2024 --test -Dwarnings "$here/probe-fault.rs" -o "$tmp/probe-fault"
"$tmp/probe-fault"
