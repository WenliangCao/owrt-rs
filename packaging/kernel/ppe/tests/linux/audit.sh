#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Audit Kbuild's actual relocatable object, including its cold paths.
# Arguments refer to the private staged copy made by tests/objects.sh.
set -euo pipefail
export LC_ALL=C
linux=$1
m=$2
work=$3
cross=${CROSS_COMPILE:?Filogic SDK compiler prefix}
obj=$m/ppe_rs/core.o
limit=$(sed -n 's/^CONFIG_FRAME_WARN=//p' "$linux/.config")
[[ $limit =~ ^[1-9][0-9]*$ ]]
"${cross}objdump" -h "$obj" | awk '
    /file format elf64-littleaarch64/ { arm=1 }
    $1 ~ /^[0-9]+$/ { name=$2 }
    /ALLOC/ && name !~ /^\.(text|rodata|data|bss)$/ { print name; bad=1 }
    END { exit !arm || bad }'
"${cross}nm" -u "$obj" | awk '
    $2 !~ /^(ppe_os_[a-z0-9_]+|memcpy|memcmp|memset|memmove)$/ { print; bad=1 }
    END { exit !NR || bad }'
"${cross}objdump" -d --no-show-raw-insn "$obj" | awk '
    $1 ~ /^[0-9a-f]+:$/ {
        # A branch address like d10 is not a vector register.
        sub(/^[ \t]+/, "")
        sub(/[ \t]+[0-9a-f]+ <.*/, "")
        if ($2 ~ /^(brk|udf|\.inst|\.word)$/ ||
            /[[:space:]{,]([bhsdqvzp][0-9]+|fpcr|fpsr)([^a-zA-Z0-9_]|$)/) { print; bad=1 }
        count++
    }
    END { exit !count || bad }'
"${cross}objdump" -d "$obj" | perl "$linux/scripts/checkstack.pl" arm64 0 | awk -v limit="$limit" '
    NR == 1 { print "PPE-FRAME limit=" limit, $0 }
    { sub(/^.*:[[:space:]]*/, "") }
    !/^[0-9]+$/ || $0 + 0 > limit { print; bad=1 }
    END { exit !NR || bad }'

# Negative controls. Never edit the checked-out sources or Linux headers.
# A failed update must leave both the old object and its command record
# intact. A subsequent valid invocation must regenerate the same bytes.
[[ $m == "$work/drivers/net/ethernet/mediatek" && -d $m/ppe_rs ]]
cmd=$m/ppe_rs/.core.o.cmd
script=$m/ppe_rs/sections.lds
cp "$script" "$work/sections.orig"
sha256sum "$obj" "$cmd" > "$work/previous"
build() {
    make -C "$linux" M="$m" ARCH=arm64 CONFIG_NET_MEDIATEK_SOC=m OWRT_PPE=rust \
        "$@" ppe_rs/core.o
}
fail() {
    local reason=$1
    shift
    if build "$@" >"$work/$reason.log" 2>&1 || ! grep -Fq PPE-RS "$work/$reason.log"; then
        tail -20 "$work/$reason.log" >&2
        exit 1
    fi
    sha256sum --quiet -c "$work/previous"
}
fail rustc PPE_SYSROOT="$work/not-a-sysroot"
grep -q 'E0463' "$work/rustc.log"
printf '\nSECTIONS { bad = ; }\n' >> "$script"
fail ld
grep -q 'syntax error' "$work/ld.log"
cp "$work/sections.orig" "$script"
printf '\nEXTERN(unexpected_ppe_import)\n' >> "$script"
fail imports
grep -q 'unexpected_ppe_import' "$work/imports.log"
cp "$work/sections.orig" "$script"
build >"$work/recover.log" 2>&1
grep -Fq PPE-RS "$work/recover.log"
sha256sum --quiet -c "$work/previous"
echo PPE-KBUILD-PASS
