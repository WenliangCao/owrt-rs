#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Apply the optional runtime snapshot to private C and Rust mt76 source trees.
# The arguments are source roots (the directories containing debugfs.c), not
# kernel output trees. This file never touches an OpenWrt board or install tree.
set -eu
cd "$(dirname "$0")"
patch_file=$PWD/diagnostic.patch
check() {
    tree=$(cd "$1" && pwd)
    source=$tree/debugfs.c
    if [ -r "$source" ] && grep -q 'mt76 RX memory snapshot' "$source"; then
        # Reject stale readers, including versions missing occupancy fields.
        patch --quiet --batch --dry-run --reverse --force --fuzz=0 -d "$tree" -p1 < "$patch_file"
        return
    fi
    [ -r "$source" ] || { echo "missing mt76 source: $source" >&2; exit 1; }
    patch --quiet --batch --dry-run --fuzz=0 -d "$tree" -p1 < "$patch_file"
}
apply() {
    tree=$(cd "$1" && pwd)
    if grep -q 'mt76 RX memory snapshot' "$tree/debugfs.c"; then
        return
    fi
    patch --quiet --batch --fuzz=0 -d "$tree" -p1 < "$patch_file"
}
[ "$#" -eq 2 ] || { echo "usage: $0 C_MT76_SOURCE_ROOT RUST_MT76_SOURCE_ROOT" >&2; exit 2; }
check "$1"
check "$2"
apply "$1"
apply "$2"
