#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ref=${1:?pass the published OpenWrt mtk_eth_soc.c}
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
hash=$(sha256sum "$ref" | cut -d' ' -f1)
case "$hash" in
    4b1923577c0bb3f2c647b931a0bbb0cad4db49d8649e6dd8df5a4531ef47fbfe|098b85b0ed332e868dbe641206df3dceb7609f71fdc1fc1ab22cd30de8d44bc6) ;;
    *) exit 1 ;;
esac
python3 - "$ref" "$tmp" <<'PY'
from pathlib import Path
import re,sys
source=Path(sys.argv[1]).read_text()
hdr=Path(sys.argv[1]).with_name("mtk_eth_soc.h").read_text()
names=r"MTK_QTX_(?:SCH_\w+|OFFSET)|MTK_PHY_IAC|MTK_PPSC|PPSC_MDC_\w+|MISC_MDC_TURBO|MTK_MAC_MISC_V3|MDC_MAX_\w+|PHY_IAC_\w+"
definitions="\n".join(re.findall(r"^#define\s+(?:"+names+r")(?:\([^\n]*?\))?[ \t]+[^\n]*$",hdr,re.M))
mdio=source[source.index('static int mtk_mdio_busy_wait('):source.index('static int mt7621_gmac0_rgmii_adjust(')]
scheduler=source[source.index('static void mtk_set_queue_speed('):source.index('static void mtk_gdm_mac_link_up(')]
clock=source[source.index('static void mtk_mdio_config('):source.index('static int mtk_mdio_init(')]
divider="static u32 stock_divider(u32 max_clk) {\n"
formula=re.search(r"eth->mdc_divider = (min_t\(.*?\));", source)
assert formula
divider+=f"return {formula[1]};" + "}\n"
Path(sys.argv[2],"extracted.h").write_text(definitions+"\n"+mdio+scheduler+clock+divider)
PY
"${CC:-cc}" -std=c11 -O2 -Wall -Werror -I"$tmp" -c "$here/link-differential.c" -o "$tmp/oracle.o"
sed "s|LINK_PATH|$here/../src/link.rs|" "$here/link-differential.rs" > "$tmp/main.rs"
"${RUSTC:-rustc}" --edition=2024 -Dwarnings -Copt-level=2 -Clink-arg="$tmp/oracle.o" "$tmp/main.rs" -o "$tmp/compare"
"$tmp/compare"
