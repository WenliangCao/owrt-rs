#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# Component/failure tests. The optional soft-float target and full Image
# tests are separate conclusions from host behavioral equivalence.
set -euo pipefail
export LC_ALL=C
ulimit -c 0
here=$(cd "$(dirname "$0")" && pwd)
dir=$(realpath -e "${1:?path to pristine OpenWrt Linux drivers/net/ethernet/mediatek}")
ref=$dir/mtk_eth_soc.c
case $(sha256sum "$ref" | cut -d' ' -f1) in
    4b1923577c0bb3f2c647b931a0bbb0cad4db49d8649e6dd8df5a4531ef47fbfe) pins=stock.sha256 ;;
    098b85b0ed332e868dbe641206df3dceb7609f71fdc1fc1ab22cd30de8d44bc6) pins=stock.25.12.7.sha256 ;;
    *) echo 'Unrecognized source FE oracle' >&2; exit 1 ;;
esac
(cd "$dir" && sha256sum --strict -c "$here/../$pins")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
sed '/^#include "/d' "$here/../table.c" >"$tmp/table-body.h"
"${CC:-cc}" -std=c17 -Wall -Wextra -Werror -Wno-unused-parameter -I"$tmp" \
    "$here/table-host.c" -o "$tmp/table"
"$tmp/table"
for group in probe-sram probe-fault control-fault hw-activation link-host dma-unit rx-check; do
    echo "=== $group"
    "$here/$group.sh"
done
for group in hw-host tx-run link-differential stats-host; do
    echo "=== $group"
    "$here/$group.sh" "$ref"
done
FE_IRQ_STOCK_C=$ref "$here/irq-host.sh"
"$here/wed-consumer.sh" "$dir/mtk_wed.c"
"$here/wed-consumer.sh" "$dir/mtk_wed.c" --order
echo FE-COMPONENTS-PASS
