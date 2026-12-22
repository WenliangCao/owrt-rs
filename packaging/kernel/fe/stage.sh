#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Stage last (WED -> PPE -> FE), only on an unpacked, disposable kernel tree.
set -euo pipefail
export LC_ALL=C
here=$(cd "$(dirname "$0")" && pwd)
[[ $# == 1 ]] || { echo "usage: $0 PATCHED_LINUX_TREE" >&2; exit 2; }
cd "$(realpath "$1")/drivers/net/ethernet/mediatek"
[[ ! -e fe_rs && ! -L fe_rs ]] || { echo "already staged" >&2; exit 1; }
# This C oracle is never overwritten by the WED/PPE/FE adapters.
# Select the complete preimage set by its exact OpenWrt-patched bytes.
case $(sha256sum mtk_ppe.c | cut -d' ' -f1) in
    da5cfb508edf8ab27b4ada23c92abea5b44888db5566a42a04de6e92c42fe0b8) suffix= ;;
    a0b78f28dd32e08a50840905a0c61dcad125d5814c2c13d1db35a45c1ef02078) suffix=.25.12.7 ;;
    *) echo 'Unrecognized patched PPE core' >&2; exit 1 ;;
esac
profile=stock
if [[ -d wed_rs ]]; then profile=wed; fi
if [[ -d ppe_rs ]]; then
    if [[ $profile == wed ]]; then profile=wed-ppe; else profile=ppe; fi
fi
while read -r hash file; do
    [[ -f $file && ! -L $file ]]
done < "$here/$profile$suffix.sha256"
sha256sum --strict -c "$here/$profile$suffix.sha256"
tmp=$(mktemp -d .fe-stage.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
# Keep the C fallback unmodified. Only the FE candidate using the stock
# WED backend links an alternate translation unit with the supplier lifetime
# and RTNL ordering contracts already provided by the Rust WED backend.
if [[ $profile == stock || $profile == ppe ]]; then
    [[ ! -e mtk_wed_fe.c && ! -L mtk_wed_fe.c ]]
    case "$suffix" in
        "") consumer=b0f3e13471fe46ce7a94d027824d8ada18d0c27df94008d7e00242a2f4c03e12; order=4b7a877402c89b78d9a52ed41ed5c8264e3fc1b72402455183381cc5126416ec; lease=af30cf85359765fd0bfba53776a59e3b104f5cf4d606c92d667f6fcacce41a2d ;;
        .25.12.7) consumer=04f5840312f77fcebefa1071dc8b370cb8ed95c5f05436fa481edda613aee982; order=8f40fec383a6d2af2a822d2b99202bcb3bb8d12d5941a74f7b50b17a2657db29; lease=137d08a6af70f45a9e6462c28181fa19cc882ec658b954c69147cb005bd2ca27 ;;
    esac
    patch --fuzz=0 --batch -o "$tmp/consumer.c" mtk_wed.c <"$here/wed-consumer$suffix.patch"
    printf '%s  %s\n' "$consumer" "$tmp/consumer.c" | sha256sum --strict -c -
    patch --fuzz=0 --batch -o "$tmp/mtk_wed_fe.c" "$tmp/consumer.c" <"$here/wed-order$suffix.patch"
    printf '%s  %s\n' "$order" "$tmp/mtk_wed_fe.c" | sha256sum --strict -c -
    cp mtk_wed_debugfs.c "$tmp/mtk_wed_debugfs_fe.c"
    cp mtk_ppe_offload.c "$tmp/mtk_ppe_offload_fe.c"
    if [[ $profile == ppe ]]; then
        cp ppe_rs/tc.c "$tmp/tc_fe.c"
        patch --batch --fuzz=0 -d "$tmp" -p1 <"$here/wed-lifetime-ppe.patch"
        printf '%s  %s\n' 3334e6e7599250a02a97a93de3c2450f12bb20ade7f9405b31eb5e6716013085 "$tmp/tc_fe.c" | sha256sum --strict -c -
    fi
    patch --batch --fuzz=0 -d "$tmp" -p1 <"$here/wed-lifetime$suffix.patch"
    (cd "$tmp" && sha256sum --strict -c -) <<LEASE
$lease  mtk_wed_fe.c
8aba9dc8afd4e6307ef7db32dbd1cca1e60afce906f437920cd8c07ad125b208  mtk_wed_debugfs_fe.c
22ca5bd885f3528cd1b03990464d074b02c6e71fc573dc330808938c98d9dbb8  mtk_ppe_offload_fe.c
LEASE
    # Keep the FOE payload offset and the original C consumer layout.
    awk '
    /^struct mtk_flow_entry {/ { flow=1 }
    flow && /^\tu8 type;$/ { t=$0; flow=0; next }
    t != "" {
        if ($0 != "\ts8 wed_index;") exit 1
        print "#ifdef OWRT_FE_WED_LEASE"
        print "\ts32 wed_flow_id;"
        print t
        print "#else"
        print t
        print
        print "#endif"
        t=""; n++; next
    }
    { print }
    END { if (n != 1 || t != "") exit 1 }
    ' mtk_ppe.h >"$tmp/mtk_ppe.h"
fi
# Preserve the precise stock debugfs root we own. A later lookup by
# "ppe0" cannot tell us which provider owns a name collision. The Rust PPE
# implementation already tracks and synchronously closes its own roots.
[[ ! -e mtk_ppe_debugfs_fe.c && ! -L mtk_ppe_debugfs_fe.c ]]
awk '
    { print }
    /^\troot = debugfs_create_dir\(ppe->dirname, NULL\);$/ {
        print "\tif (IS_ERR_OR_NULL(root))"
        print "\t\treturn 0;"
        print "\tppe->eth->fe_ppe_debug[index] = root;"
        n++
    }
    END { if (n != 1) exit 1 }
' mtk_ppe_debugfs.c >"$tmp/mtk_ppe_debugfs_fe.c"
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
    print "\tbool fe_ppe_pending; /* independent stop witness */"
    print "\tbool fe_recovery_failed; /* RTNL: no DMA before full reinit */"
    print "#if !defined(OWRT_RUST_PPE) && defined(CONFIG_DEBUG_FS)"
    print "\tstruct dentry *fe_ppe_debug[MTK_MAX_DEVS];"
    print "#endif"
    print "#endif"
    n++; next
}
/^\tstruct notifier_block[[:space:]]+device_notifier;$/ {
    print
    print "#ifdef OWRT_RUST_FE"
    print "\tstruct bpf_prog __rcu *fe_prog; /* one reference per netdev */"
    print "#endif"
    m++; next
}
{print}
END { if (n != 1 || m != 1) exit 1 }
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
if [[ -f $tmp/mtk_wed_fe.c ]]; then
    for name in mtk_wed_fe.c mtk_wed_debugfs_fe.c mtk_ppe_offload_fe.c; do
        [[ ! -e $name && ! -L $name ]]
    done
    if [[ -f $tmp/tc_fe.c ]]; then
        [[ ! -e ppe_rs/tc_fe.c && ! -L ppe_rs/tc_fe.c ]]
        mv -T "$tmp/tc_fe.c" ppe_rs/tc_fe.c
    fi
    for name in mtk_wed_fe.c mtk_wed_debugfs_fe.c mtk_ppe_offload_fe.c mtk_ppe.h; do
        mv -T "$tmp/$name" "$name"
    done
fi
mv -T "$tmp/mtk_ppe_debugfs_fe.c" mtk_ppe_debugfs_fe.c
mv -T "$tmp/fe_rs" fe_rs
mv -f "$tmp/mtk_eth_soc.h" mtk_eth_soc.h
mv -f "$tmp/Makefile" Makefile
printf 'FE staged for %s. Select OWRT_FE=rust explicitly; otherwise C.\n' "$profile"
