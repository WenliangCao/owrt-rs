#!/bin/sh
set -eu
for v in V M; do
    ref=0779ba252728b38761843698ed1c226c7aa588bb
    if [ "$v" = M ]; then ref=6254af6a83417186080ee5703ff1077645548ad6; fi
    git show "$ref:packaging/image/mt7981b/owrt-s4.init" | sed -n '1,/^find_active_5g_conf()/{ /^find_active_5g_conf()/!p; }; /^configure()/,/^}/p' >"$1/s4$v"
    grep -q '^configure()' "$1/s4$v"
    echo configure >>"$1/s4$v"
done
