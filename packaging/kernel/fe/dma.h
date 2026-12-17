// SPDX-License-Identifier: GPL-2.0-only
#ifndef OWRT_FE_DMA_H
#define OWRT_FE_DMA_H

/* All fields match src/dma.rs exactly; no C bool or kernel-sized types cross
 * by value in these fixed ABI snapshots.
 */
struct fe_dma_config {
	u32 qdma, sram, hwlro, page_pool;
	u32 fq_count, fq_chunk, fq_page;
	u32 tx_count, rx_count, lro_count, rx_rings, tx_queues, netdevs;
	u32 tx_stride, rx_stride;
	u32 fq_head, fq_tail, fq_count_reg, fq_blen;
	u32 tx_ctx, tx_dtx, tx_crx, tx_drx;
	u32 qtx_cfg, qtx_sch, qtx_offset, qtx_rate_reg, qtx_threshold, qtx_rate, qtx_schedule;
	u32 p_tx_ptr, p_tx_count, p_tx_ctx, p_tx_reset_bit;
	u32 p_rx[4], q_rx[4], rx_offset, rx_reset_base;
	u32 fc_reg, hred_reg, fc, q_glo, p_glo, q_set, q_clr, p_qset, p_set;
};
struct fe_lro_config {
	u32 dw1, dw2, dw3, ring_stride, val1, val2, val3;
	u32 ctrl0, ctrl2, ctrl3, score, timer;
	u32 val_ctrl0, val_ctrl2, val_ctrl3, val_score, val_timer, relinquish, busy, enabled;
};

#ifndef OWRT_FE_DMA_TYPES_ONLY
void fe_os_dma_config(struct mtk_eth *eth, struct fe_dma_config *cfg);
int fe_os_dma_wait_init(struct mtk_eth *eth, u32 reg);
void fe_os_dma_disable(struct mtk_eth *eth, u32 reg);
bool fe_os_dma_busy(struct mtk_eth *eth, u32 reg);
void fe_os_dma_sleep(void);
void fe_os_dma_publish(void);
bool fe_os_dma_fq_ring(struct mtk_eth *eth, bool sram, u32 bytes, u64 *phys);
void fe_os_dma_fq_destroy(struct mtk_eth *eth, bool sram, u32 bytes);
bool fe_os_dma_fq_map(struct mtk_eth *eth, u32 chunk, u32 bytes, u64 *output);
void fe_os_dma_fq_unmap(struct mtk_eth *eth, u32 chunk, u32 bytes);
void fe_os_dma_fq_slot(struct mtk_eth *eth, u32 offset, u64 addr, u32 next);
bool fe_os_dma_tx_alloc(struct mtk_eth *eth, bool sram, u32 count,
		       u32 bytes, u32 sram_offset, u64 *phys);
bool fe_os_dma_pdma_tx_alloc(struct mtk_eth *eth, u32 bytes, u64 *phys);
void fe_os_dma_tx_slot(struct mtk_eth *eth, u32 offset, u32 next);
void fe_os_dma_pdma_tx_slot(struct mtk_eth *eth, u32 idx);
void fe_os_dma_tx_finalize(struct mtk_eth *eth, u32 last_offset);
u32 fe_os_dma_tx_slots(struct mtk_eth *eth);
u32 fe_os_dma_rx_slots(struct mtk_rx_ring *r);
void fe_os_dma_tx_release_slot(struct mtk_eth *eth, u32 idx);
void fe_os_dma_tx_destroy(struct mtk_eth *eth, bool sram, u32 bytes);
void *fe_os_dma_netdev(struct mtk_eth *eth, u32 idx);
void fe_os_dma_reset_queue(struct net_device *dev, u32 queue);
void *fe_os_dma_lro_frag(gfp_t gfp);
static inline void *fe_os_dma_pool_get(struct page_pool *pp, dma_addr_t *dma_addr, gfp_t gfp)
{
	struct page *page = page_pool_alloc_pages(pp, gfp | __GFP_NOWARN);

	if (!page)
		return NULL;
	*dma_addr = page_pool_get_dma_addr(page) + MTK_PP_HEADROOM;
	return page_address(page);
}

void fe_os_dma_pool_put(void *pool, void *data, bool napi);
void fe_os_dma_frag_put(void *data);
void *fe_os_dma_pool(struct mtk_rx_ring *ring);
int fe_os_dma_rx_alloc_table(struct mtk_eth *eth, u32 ring, bool qdma,
			     bool lro, u32 count);
int fe_os_dma_rx_pool_create(struct mtk_eth *eth, u32 ring, bool qdma, u32 count);
int fe_os_dma_rxq_register(struct mtk_eth *eth, u32 ring, bool qdma);
int fe_os_dma_rxq_set_pool(struct mtk_eth *eth, u32 ring, bool qdma);
bool fe_os_dma_rx_alloc_desc(struct mtk_eth *eth, u32 ring, bool qdma,
			     u32 bytes, bool sram, u32 offset, u64 *phys);
void *fe_os_dma_rx_pool_slot(struct mtk_eth *eth, u32 ring, bool qdma, u64 *phys);
bool fe_os_dma_rx_needs_large_frag(struct mtk_eth *eth, u32 ring, bool qdma);
void *fe_os_dma_rx_alloc_frag(struct mtk_eth *eth, u32 ring, bool qdma);
bool fe_os_dma_rx_map(struct mtk_eth *eth, u32 ring, bool qdma, void *p, u64 *phys);
void fe_os_dma_rx_slot(struct mtk_eth *eth, u32 ring, bool qdma, u32 idx,
		       u64 phys, void *p);
void fe_os_dma_rx_finalize(struct mtk_eth *eth, u32 ring, bool qdma, u32 ptr);
void *fe_os_dma_rx_take_slot(struct mtk_eth *eth, u32 ring, bool qdma, u32 idx);
void fe_os_dma_rx_unmap(struct mtk_eth *eth, u32 ring, bool qdma, u32 idx);
struct mtk_rx_ring *fe_os_dma_rx_ring(struct mtk_eth *eth, u32 ring, bool qdma);
void fe_os_dma_rx_destroy(struct mtk_eth *eth, u32 ring, bool qdma, bool sram, u32 bytes);
void *fe_os_dma_alloc_lro_process(void);
void fe_os_dma_lro_config(struct fe_lro_config *cfg);
bool fe_os_dma_has_pool(struct mtk_eth *eth);

#endif
#endif
