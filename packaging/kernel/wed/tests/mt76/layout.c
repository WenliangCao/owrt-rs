// SPDX-License-Identifier: GPL-2.0-only
/* Let the AArch64 compiler expose the actual types and cache alignment. */
#include "mt7915/mt7915.h"
#include "dma.h"
#include "mtk_eth_soc.h"
#include "mtk_wed.h"
#include "mtk_wed_wo.h"
#include "mtk_ppe.h"

#define BYTES(name, size) const char bytes_##name[size] = {}
#define TYPE(type) BYTES(type, sizeof(struct type))
TYPE(mt76_dev);
TYPE(mt7915_dev);
TYPE(mt76_queue);
TYPE(mt76_queue_entry);
TYPE(mt76_txwi_cache);
TYPE(mt76_desc);
TYPE(page_pool);
TYPE(xa_node);
TYPE(mtk_wed_device);
TYPE(mtk_wed_hw);
TYPE(mtk_wed_buf);
TYPE(mtk_wdma_desc);
TYPE(mtk_wed_bm_desc);
TYPE(mtk_wed_wo);
TYPE(mtk_wed_wo_queue_desc);
TYPE(mtk_wed_wo_queue_entry);
TYPE(mtk_ppe);
TYPE(mtk_mib_entry);
TYPE(mtk_foe_accounting);
TYPE(mtk_flow_entry);
BYTES(rx_fragment, MT_RX_BUF_SIZE);
BYTES(rx_dma, SKB_WITH_OVERHEAD(MT_RX_BUF_SIZE));
BYTES(rxwi_request, L1_CACHE_ALIGN(sizeof(struct mt76_txwi_cache)));
BYTES(foe, MTK_FOE_ENTRY_V2_SIZE);
BYTES(ppe_foe, MTK_PPE_ENTRIES * MTK_FOE_ENTRY_V2_SIZE);
BYTES(ppe_mib, MTK_PPE_ENTRIES * sizeof(struct mtk_mib_entry));
BYTES(ppe_accounting, MTK_PPE_ENTRIES * sizeof(struct mtk_foe_accounting));
BYTES(ppe_flow_heads, (MTK_PPE_ENTRIES / 4) * sizeof(struct hlist_head));

static_assert(PAGE_SIZE == 4096);
static_assert(XA_CHUNK_SHIFT == 6);
static_assert(MT7915_RX_RING_SIZE == 1536);
static_assert(MT7915_WED_RX_TOKEN_SIZE == 12288);
static_assert(MT7915_HW_TOKEN_SIZE == 4096);
static_assert(MT_RX_BUF_SIZE == 2048);
static_assert(MTK_WED_RX_QUEUES == 2);
static_assert(sizeof(struct mt76_desc) == 16);
static_assert(sizeof(struct mt76_queue_entry) == 40);
static_assert(sizeof(struct mtk_wed_bm_desc) == 8);
static_assert(sizeof(struct mtk_wdma_desc) == 16);
