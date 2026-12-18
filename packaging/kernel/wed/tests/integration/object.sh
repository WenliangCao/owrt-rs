#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Audit the final freestanding object with the target kernel's own frame limit.
set -euo pipefail
export LC_ALL=C
linux=$(realpath "${1:?ARM64 kernel tree}")
obj=$(realpath "${2:?linked wed_rs/core.o}")
limit=$(sed -n 's/^CONFIG_FRAME_WARN=//p' "$linux/.config")
[[ $limit =~ ^[1-9][0-9]*$ ]]
objdump -h "$obj" | awk '
    /file format elf64-littleaarch64/ { arm = 1 }
    $1 ~ /^[0-9]+$/ { name = $2 }
    /ALLOC/ && name !~ /^\.(text|rodata|data|bss)$/ { print name; bad = 1 }
    END { exit !arm || bad }'
nm -u "$obj" | awk '
    $2 !~ /^(wed_[a-z0-9_]+|memcpy|memset|seq_put_decimal_ull|seq_write)$/ { print; bad = 1 }
    END { exit !NR || bad }'
# Drop branch destinations (hex addresses such as d10 look like registers).
objdump -d --no-show-raw-insn "$obj" | awk '
    $1 ~ /^[0-9a-f]+:$/ {
        sub(/^[ \t]+/, "")
        sub(/[ \t]+[0-9a-f]+ <.*/, "")
        if ($2 ~ /^(brk|udf|\.inst|\.word)$/ ||
            /[[:space:]{,]([bhsdqvzp][0-9]+|fpcr|fpsr)([^a-zA-Z0-9_]|$)/) { print; bad = 1 }
        count++
    }
    END { exit !count || bad }'
objdump -d "$obj" | perl "$linux/scripts/checkstack.pl" arm64 0 | awk -v limit="$limit" '
    NR == 1 { print "Largest observed Rust frame", $0 }
    { sub(/^.*:[[:space:]]*/, "") }
    !/^[0-9]+$/ || $0 + 0 > limit { print; bad = 1 }
    END { exit !NR || bad }'
size "$obj"
echo WED-OBJECT-PASS
