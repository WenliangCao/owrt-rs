#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Stage last (WED -> PPE -> FE), only on an unpacked, disposable kernel tree.
set -euo pipefail
export LC_ALL=C
here=$(cd "$(dirname "$0")" && pwd)
[[ $# == 1 ]] || { echo "usage: $0 PATCHED_LINUX_TREE" >&2; exit 2; }
cd "$(realpath "$1")/drivers/net/ethernet/mediatek"
[[ ! -e fe_rs && ! -L fe_rs ]] || { echo "already staged" >&2; exit 1; }
profile=stock
if [[ -d wed_rs ]]; then profile=wed; fi
if [[ -d ppe_rs ]]; then
    if [[ $profile == wed ]]; then profile=wed-ppe; else profile=ppe; fi
fi
while read -r hash file; do
    [[ -f $file && ! -L $file ]]
done < "$here/$profile.sha256"
sha256sum --strict -c "$here/$profile.sha256"
tmp=$(mktemp -d .fe-stage.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
mkdir -p "$tmp/fe_rs/src"
cp "$here"/src/*.rs "$tmp/fe_rs/src/"
cp "$here"/*.{h,c,mk,lds,awk} "$tmp/fe_rs/"
# Import only the immutable, ABI-typed clock names, register maps and device
# tables from the hash-locked source. No function body or C dispatch is copied.
sed -n '1,7p; /^static const struct mtk_reg_map /,/^};$/p;
    /^static const char \* const mtk_clks_source_name/,/^};$/p;
    /^#define DESC_SIZE(/,/^MODULE_DEVICE_TABLE(of, of_mtk_match);$/p' \
    mtk_eth_soc.c > "$tmp/fe_rs/board.inc"
[[ $(grep -c '^static const struct mtk_soc_data ' "$tmp/fe_rs/board.inc") == 10 ]]
[[ $(grep -c '^static const struct mtk_reg_map ' "$tmp/fe_rs/board.inc") == 4 ]]
grep -q '^MODULE_DEVICE_TABLE(of, of_mtk_match);$' "$tmp/fe_rs/board.inc"
# All cooperating objects in this directory see the same layout. Do not shift
# the existing fields, which are also used by the PPE and WED adapters.
awk '
/^\t} reset;$/ {
    print
    print "#ifdef OWRT_RUST_FE"
    print "\tdma_addr_t fe_fq_map[MTK_FQ_DMA_HEAD];"
    print "\tu8 fe_active; /* RTNL: successfully opened MACs, not IFF_UP */"
    print "\tstruct device *fe_retired_domain; /* old mappings until idle */"
    print "\tbool fe_retained; /* idle not witnessed: do not free or rebind */"
    print "\tbool fe_running; /* gates IRQ rearm during teardown */"
    print "#endif"
    n++; next
}
{print}
END { if (n != 1) exit 1 }
' mtk_eth_soc.h > "$tmp/mtk_eth_soc.h"
{ cat Makefile; cat <<'MAKE'

ifeq ($(OWRT_FE),rust)
include $(src)/fe_rs/fe.mk
else ifneq ($(strip $(OWRT_FE)),)
ifneq ($(OWRT_FE),c)
$(error OWRT_FE must be c or rust)
endif
endif
MAKE
} > "$tmp/Makefile"
mv -T "$tmp/fe_rs" fe_rs
mv -f "$tmp/mtk_eth_soc.h" mtk_eth_soc.h
mv -f "$tmp/Makefile" Makefile
printf 'FE staged for %s. Select OWRT_FE=rust explicitly; otherwise C.\n' "$profile"
