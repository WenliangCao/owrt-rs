#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Scan only a disposable, freshly unpacked public firmware tree. Its stock
# 0600 files must not be skipped or chmodded. Mount it read-only in a fresh
# mount/network namespace; the unprivileged caller creates the JSON receipt.
set -euo pipefail
s=$(cd "$(dirname "$0")" && pwd -P)
root=$(realpath "${1:?unpacked firmware}")
out=$(realpath -m "${2:?new report outside the scanned tree}")
[[ $root != / && -d $root/lib/apk/db && -f $root/etc/openwrt_release && ! -e $out && ! -L $out ]]
case "$out" in "$root"|"$root"/*) exit 2;; esac
tmp=$(mktemp "$(dirname "$out")/.elf-receipt.XXXXXXXX")
trap 'rm -f -- "$tmp"' EXIT
sudo unshare --mount --propagation private --net -- sh -eu -c '
    mount --bind "$1" "$1"
    mount -o remount,bind,ro "$1"
    exec /usr/bin/python3 -I "$2/verify-elf.py" "$1" -
' sh "$root" "$s" >"$tmp"
# Publish only the validated graph (never file contents).
python3 - "$tmp" <<'PY'
import json,sys
m=json.load(open(sys.argv[1]))
assert m['counts']['objects']==len(m['objects'])>0
assert sum(len(k['dependencies']) for k in m['objects'].values())==m['counts']['DT_NEEDED_edges']>0
print(m['counts'])
PY
mv -- "$tmp" "$out"
