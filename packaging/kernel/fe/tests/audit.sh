#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Static checks on the actual ARM64 relocatable Rust core (not a host fixture).
set -euo pipefail
export LC_ALL=C
linux=$1
m=$2
work=$3
cross=${CROSS_COMPILE:?Filogic SDK compiler prefix}
obj=$m/fe_rs/core.o
limit=$(sed -n 's/^CONFIG_FRAME_WARN=//p' "$linux/.config")
[[ $limit =~ ^[1-9][0-9]*$ ]]
"${cross}objdump" -h "$obj" | awk '
    /file format elf64-littleaarch64/ { arm=1 }
    $1 ~ /^[0-9]+$/ { name=$2 }
    /ALLOC/ && name !~ /^\.(text|rodata|data|bss)$/ { print name; bad=1 }
    END { exit !arm || bad }'
"${cross}nm" -u "$obj" | awk -f "$m/fe_rs/imports.awk"
"${cross}objdump" -d --no-show-raw-insn "$obj" | awk '
    $1 ~ /^[0-9a-f]+:$/ {
        # Strip absolute branch destinations and symbol names before looking
        # for registers; addresses such as d10 are not vector registers.
        sub(/^[ \t]*[0-9a-f]+:[ \t]+/, "")
        sub(/[ \t]+[0-9a-f]+ <.*/, "")
        sub(/[ \t]+\/\/.*/, "")
        if ($1 ~ /^(brk|udf|\.inst|\.word|\.long|\.quad)$/ ||
            /[[:space:]{,]([bhsdqvzp][0-9]+|fpcr|fpsr|fpmr)([^a-zA-Z0-9_]|$)/) {
            print; bad=1
        }
        count++
    }
    END { exit !count || bad }'
"${cross}objdump" -d "$obj" | perl "$linux/scripts/checkstack.pl" arm64 0 | awk -v limit="$limit" '
    NR == 1 { print "FE-FRAME limit=" limit, $0 }
    { sub(/^.*:[[:space:]]*/, "") }
    !/^[0-9]+$/ || $0 + 0 > limit { print; bad=1 }
    END { exit !NR || bad }'
"${cross}size" -A "$obj" | tee "$work/fe-sizes"
echo FE-ARM64-AUDIT-PASS
