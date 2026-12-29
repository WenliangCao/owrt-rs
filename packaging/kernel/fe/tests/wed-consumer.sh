#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
set -euo pipefail
export LC_ALL=C
here=$(cd "$(dirname "$0")" && pwd)
if [[ $# != 1 && ($# != 2 || $2 != --order) ]]; then
    echo "usage: $0 /path/to/stock/mtk_wed.c [--order]" >&2
    exit 2
fi
expected=$(sha256sum "$1" | cut -d' ' -f1)
case "$expected" in
    54e78000e22ef94cfa0ff213d87679761cebf6e2905cf7f725e2ae77fe38680b)
        suffix=; projected=b0f3e13471fe46ce7a94d027824d8ada18d0c27df94008d7e00242a2f4c03e12 ;;
    063055184a6e490351a4993fcdeb904e64fb4c04754b64e36b57c53bee8d075c)
        suffix=.25.12.7; projected=04f5840312f77fcebefa1071dc8b370cb8ed95c5f05436fa481edda613aee982 ;;
    *) exit 1 ;;
esac
printf '%s  %s\n' "$expected" "$1" | sha256sum --strict -c -
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
patch --fuzz=0 -o "$tmp/mtk_wed_fe.c" "$1" < "$here/../wed-consumer$suffix.patch"
printf '%s  %s\n' "$expected" "$1" | sha256sum --strict --quiet -c -
candidate=$tmp/mtk_wed_fe.c
if [[ ${2:-} == --order ]]; then
    printf '%s  %s\n' "$projected" "$candidate" |
        sha256sum --strict -c -
    patch --fuzz=0 -o "$tmp/ordered.c" "$candidate" < "$here/../wed-order$suffix.patch"
    candidate=$tmp/ordered.c
fi
python3 "$here/wed-consumer.py" "$candidate" > "$tmp/test.c"
"${CC:-cc}" -std=c17 -Wall -Wextra -Wno-sign-compare -Werror "$tmp/test.c" -o "$tmp/test"
"$tmp/test"
