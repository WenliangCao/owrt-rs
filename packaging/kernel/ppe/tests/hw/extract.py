# SPDX-License-Identifier: GPL-2.0-only
"""Compile the original register, MIB, reset and lifetime functions without edits."""
import hashlib
from pathlib import Path
import sys

linux, out = map(Path, sys.argv[1:])
(source,) = linux.glob("drivers/net/*/mediatek/mtk_ppe.c")


def checked(name, digest):
    data = source.with_name(name).read_bytes()
    if hashlib.sha256(data).hexdigest() != digest:
        raise SystemExit(f"unexpected OpenWrt 25.12.6 input {name}")
    return data.decode()


code = checked("mtk_ppe.c", "da5cfb508edf8ab27b4ada23c92abea5b44888db5566a42a04de6e92c42fe0b8")
header = checked("mtk_ppe.h", "a87058ba81a2a7388bcf54056d8178c638d0682f3c837985386293f121476f19")
regs = checked("mtk_ppe_regs.h", "26d8e6abee2b08af5c197ea83c3921e07101dcc6a3e06bb61ad95f8e3b3b109b")
(out / "mtk_ppe_regs.h").write_text(regs)
header = header[header.index("#define MTK_PPE_ENTRIES_SHIFT"):header.index("void __mtk_ppe_check_skb")]
(out / "types.h").write_text(header.replace("struct mtk_ppe {", "struct mtk_ppe { bool flow_lock, running;"))
functions = ["mtk_ppe_" + name for name in ("init", "deinit", "start", "stop", "update_mtu", "prepare_reset", "mib_entry_read")]
(out / "original.inc").write_text(
    "".join(f"#define {fn} original_{fn}\n" for fn in functions)
    + code[code.index("static void ppe_w32"):code.index("static u32 mtk_eth_timestamp")]
    + code[code.index("static int mtk_ppe_wait_busy"):code.index("static u32 mtk_ppe_hash_entry")]
    + code[code.index("int mtk_ppe_prepare_reset"):]
    + "".join(f"#undef {fn}\n" for fn in functions)
)
