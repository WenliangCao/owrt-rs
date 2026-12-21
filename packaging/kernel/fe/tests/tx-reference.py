#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Isolate the original descriptor encoders, retaining their exact C bodies."""
import hashlib
import pathlib
import sys

source = pathlib.Path(sys.argv[1]).read_bytes()
if hashlib.sha256(source).hexdigest() not in (
    "4b1923577c0bb3f2c647b931a0bbb0cad4db49d8649e6dd8df5a4531ef47fbfe",
    "098b85b0ed332e868dbe641206df3dceb7609f71fdc1fc1ab22cd30de8d44bc6",
):
    raise ValueError("unrecognized FE descriptor oracle")
text = source.decode()

print(r"""
#include <stdint.h>
#include <stdbool.h>
typedef uint32_t u32;
#define WRITE_ONCE(a,b) ((a) = (b))
#define MTK_HAS_CAPS(c,f) (((c) & (f)) == (f))
#define MTK_36BIT_DMA 1
#define TX_DMA_SWC (1u << 14)
#define TX_DMA_PLEN0(s) (((s) & eth->soc->tx.dma_max_len) << eth->soc->tx.dma_len_offset)
#define TX_DMA_PQID 15u
#define FIELD_PREP(mask, value) ((value) & (mask))
#define TX_DMA_LS0 (1u << 30)
#define TX_DMA_FPORT_SHIFT 25
#define TX_DMA_TSO (1u << 28)
#define TX_DMA_CHKSUM (7u << 29)
#define TX_DMA_INS_VLAN (1u << 16)
#define TX_DMA_PREP_ADDR64(addr) (((addr) >> 32) & 15u)
#define TX_DMA_FPORT_SHIFT_V2 8
#define TX_DMA_SWC_V2 (1u << 30)
#define QID_BITS_V2(x) (((x) & 63u) << 16)
#define TX_DMA_TSO_V2 (1u << 31)
#define TX_DMA_CHKSUM_V2 (7u << 28)
#define TX_DMA_SPTAG_V3 (1u << 27)
#define TX_DMA_INS_VLAN_V2 (1u << 16)
enum { MTK_GMAC1_ID, MTK_GMAC2_ID, MTK_GMAC3_ID };
enum { PSE_GDM1_PORT=1, PSE_GDM2_PORT=2, PSE_GDM3_PORT=15 };
struct mtk_tx_dma { u32 txd1, txd2, txd3, txd4; };
struct mtk_tx_dma_v2 { u32 txd1, txd2, txd3, txd4, txd5, txd6, txd7, txd8; };
struct mtk_soc_data { struct { unsigned dma_max_len, dma_len_offset; } tx; unsigned caps, version; };
struct mtk_eth { const struct mtk_soc_data *soc; };
struct mtk_mac { struct mtk_eth *hw; unsigned id; };
struct net_device { struct mtk_mac mac; bool dsa; };
struct mtk_tx_dma_desc_info { uint64_t addr; u32 size, qid, vlan_tci; bool first, last, gso, csum, vlan; };
static struct mtk_mac *netdev_priv(struct net_device *dev) { return &dev->mac; }
static bool netdev_uses_dsa(struct net_device *dev) { return dev->dsa; }
static bool mtk_is_netsys_v3_or_greater(struct mtk_eth *eth) { return eth->soc->version >= 3; }
""")
start = text.index("static void mtk_tx_set_dma_desc_v1(")
end = text.index("static void mtk_tx_set_dma_desc(", start)
print(text[start:end])
print(r"""
void tx_reference(u32 *out, u32 version, u32 max_len, u32 len_shift,
                  u32 address64, u32 mac, u32 dsa, u32 qid,
                  uint64_t addr, u32 len, u32 flags, u32 last)
{
    struct mtk_soc_data soc = { .tx = { max_len, len_shift }, .caps = address64, .version = version };
    struct mtk_eth eth = { .soc = &soc };
    struct net_device dev = { .mac = { &eth, mac }, .dsa = dsa };
    struct mtk_tx_dma_desc_info info = {
        .addr = addr, .size = len, .qid = qid, .first = !!(flags & 128),
        .last = last, .gso = !!(flags & 1), .csum = !!(flags & 16),
        .vlan = !!(flags & 32), .vlan_tci = flags >> 16
    };
    struct mtk_tx_dma_v2 d = {};
    if (version == 1) mtk_tx_set_dma_desc_v1(&dev, &d, &info);
    else mtk_tx_set_dma_desc_v2(&dev, &d, &info);
    out[0] = d.txd3; out[1] = d.txd4;
    out[2] = d.txd5; out[3] = d.txd6;
    out[4] = d.txd7; out[5] = d.txd8;
}
""")
