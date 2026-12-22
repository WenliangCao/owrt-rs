#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Install only into a disposable, already OpenWrt-patched Linux tree.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
linux=$(realpath "${1:?expected a disposable Linux 6.12.112 tree}")
cd "$linux/drivers/net/ethernet/mediatek"
[[ ! -e ppe_rs && ! -L ppe_rs ]] || { echo "already staged: use fresh sources" >&2; exit 1; }
# This C oracle is never overwritten by the WED/PPE/FE adapters.
# Select the complete preimage set by its exact OpenWrt-patched bytes.
case $(sha256sum mtk_ppe.c | cut -d' ' -f1) in
    da5cfb508edf8ab27b4ada23c92abea5b44888db5566a42a04de6e92c42fe0b8) suffix= ;;
    a0b78f28dd32e08a50840905a0c61dcad125d5814c2c13d1db35a45c1ef02078) suffix=.25.12.7 ;;
    *) echo 'Unrecognized patched PPE core' >&2; exit 1 ;;
esac
abi=stock
if [[ -d wed_rs ]]; then abi=wed; fi
sha256sum --strict -c "$here/common$suffix.sha256"
sha256sum --strict -c "$here/$abi$suffix.sha256"
for f in Makefile mtk_ppe.h mtk_eth_soc.c; do
    [[ -f $f && ! -L $f ]] || exit 1
done
# Prepare every file before changing a caller. Default builds still use C.
tmp=$(mktemp -d .ppe-stage.XXXXXXXX)
mkdir -p "$tmp/ppe_rs/src"
cp "$here"/src/*.rs "$tmp/ppe_rs/src/"
cp "$here"/*.{h,c,mk,lds} "$tmp/ppe_rs/"
{ cat Makefile; cat <<'MAKE'

ifeq ($(OWRT_PPE),rust)
include $(src)/ppe_rs/ppe.mk
else ifneq ($(filter-out c,$(OWRT_PPE)),)
$(error OWRT_PPE must be c or rust)
endif
MAKE
} > "$tmp/Makefile"
# The C-only private fields and unsynchronised inline limiter disappear.
awk '
/^struct mtk_ppe \{$/ { print "#ifdef OWRT_RUST_PPE\n#include \"ppe_rs/api.h\"\n#else"; opened=1 }
opened && /^#endif$/ { print "#endif /* OWRT_RUST_PPE */"; opened=0; done=1 }
{print}
END {if (!done || opened) exit 1}' mtk_ppe.h > "$tmp/mtk_ppe.h"
# No traffic is steered into a stuck engine. Quiesce before WED teardown
# while its reservations can still be returned. Stock lacks WED #84's
# reset-work cancellation before teardown.
awk -v abi="$abi" '
/^static void mtk_remove\(/ { remove=1 }
/^\t\t\tmtk_gdm_config\(eth, target_mac->id, gdm_config\);$/ {
    print "#ifdef OWRT_RUST_PPE"
    print "\t\t\tif (!mtk_ppe_running(eth->ppe[target_mac->ppe_idx]))"
    print "\t\t\t\tgdm_config = MTK_GDMA_TO_PDMA;"
    print "#endif"; gdm++
}
remove && abi=="stock" && /stop all devices to make sure/ {
    print "#ifdef OWRT_RUST_PPE"
    print "\tdisable_delayed_work_sync(&eth->reset.monitor_work);"
    print "\tdisable_work_sync(&eth->pending_work);"
    print "#endif"
}
remove && /^\tmtk_wed_exit\(\);$/ {
    print "#ifdef OWRT_RUST_PPE\n\tmtk_ppe_deinit(eth);\n#endif"
    remove=0; closecount++
}
{print}
END {if (gdm!=1 || closecount!=1) exit 1}' mtk_eth_soc.c > "$tmp/mtk_eth_soc.c"
mv "$tmp/ppe_rs" .
for file in mtk_ppe.h mtk_eth_soc.c Makefile; do mv "$tmp/$file" "$file"; done
rmdir "$tmp"
printf 'PPE staged (%s WED). Select OWRT_PPE=rust explicitly; otherwise C.\n' "$abi"
