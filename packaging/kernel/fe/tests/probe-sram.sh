#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
# Compile the production function, not a second version of its bound check.
sed -n '/^int fe_os_sram(/,/^}/p' "$here/../probe.c" > "$tmp/probe-sram.inc"
"${CC:-cc}" -std=gnu11 -Wall -Wextra -Werror -I"$tmp" "$here/probe-sram.c" -o "$tmp/probe-sram"
"$tmp/probe-sram"
