// SPDX-License-Identifier: GPL-2.0-only
/* Linux DMA, page_pool and descriptor ABI for Rust ring management. */
#include "fe.h"
#include "dma.h"
static_assert(sizeof(struct fe_lro_config) == 20 * 4);
static_assert(sizeof(gfp_t) == sizeof(u32));
static_assert(sizeof(struct fe_dma_config) == 53 * 4);

void fe_os_dma_config(struct mtk_eth *eth, struct fe_dma_config *cfg)
{
	const struct mtk_soc_data *s = eth->soc;
	const struct mtk_reg_map *m = s->reg_map;
	bool qdma = MTK_HAS_CAPS(s->caps, MTK_QDMA);
	bool v2 = mtk_is_netsys_v2_or_greater(eth);
	bool sram = MTK_HAS_CAPS(s->caps, MTK_SRAM);
	bool sch_v3 = mtk_is_netsys_v3_or_greater(eth) && s->caps != MT7988_CAPS;

	*cfg = (struct fe_dma_config) {
		.qdma = qdma, .sram = sram, .hwlro = eth->hwlro, .page_pool = v2,
		.fq_count = s->tx.fq_dma_size, .fq_chunk = MTK_FQ_DMA_LENGTH,
		.fq_page = MTK_QDMA_PAGE_SIZE,
		.tx_count = qdma ? MTK_QDMA_RING_SIZE : s->tx.dma_size,
		.rx_count = s->rx.dma_size, .lro_count = MTK_HW_LRO_DMA_SIZE,
		.rx_rings = MTK_MAX_RX_RING_NUM, .tx_queues = MTK_QDMA_NUM_QUEUES,
		.netdevs = MTK_MAX_DEVS,
		.tx_stride = TX_DESC_OFS(eth, 1), .rx_stride = RX_DESC_OFS(eth, 1),
		.fq_head = m->qdma.fq_head, .fq_tail = m->qdma.fq_tail,
		.fq_count_reg = m->qdma.fq_count, .fq_blen = m->qdma.fq_blen,
		.tx_ctx = m->qdma.ctx_ptr, .tx_dtx = m->qdma.dtx_ptr,
		.tx_crx = m->qdma.crx_ptr, .tx_drx = m->qdma.drx_ptr,
		.qtx_cfg = m->qdma.qtx_cfg, .qtx_sch = m->qdma.qtx_sch,
		.qtx_offset = MTK_QTX_OFFSET, .qtx_rate_reg = m->qdma.tx_sch_rate,
		.qtx_threshold = (QDMA_RES_THRES << 8) | QDMA_RES_THRES,
		.qtx_rate = MTK_QDMA_TX_SCH_MAX_WFQ | (MTK_QDMA_TX_SCH_MAX_WFQ << 16),
		.qtx_schedule = MTK_QTX_SCH_MIN_RATE_EN | MTK_QTX_SCH_LEAKY_BUCKET_SIZE |
			(sch_v3 ? FIELD_PREP(MTK_QTX_SCH_MIN_RATE_MAN_V3, 1) |
				  FIELD_PREP(MTK_QTX_SCH_MIN_RATE_EXP_V3, 4)
				: FIELD_PREP(MTK_QTX_SCH_MIN_RATE_MAN, 1) |
				  FIELD_PREP(MTK_QTX_SCH_MIN_RATE_EXP, 4)) |
			(mtk_is_netsys_v1(eth) ? MTK_QTX_SCH_LEAKY_BUCKET_EN : 0),
		.p_tx_ptr = MT7628_TX_BASE_PTR0, .p_tx_count = MT7628_TX_MAX_CNT0,
		.p_tx_ctx = MT7628_TX_CTX_IDX0, .p_tx_reset_bit = MT7628_PST_DTX_IDX0,
		.p_rx = { m->pdma.rx_ptr, m->pdma.rx_cnt_cfg, m->pdma.pcrx_ptr, m->pdma.rst_idx },
		.q_rx = { m->qdma.rx_ptr, m->qdma.rx_cnt_cfg, m->qdma.qcrx_ptr, m->qdma.rst_idx },
		.rx_offset = MTK_QRX_OFFSET, .rx_reset_base = MTK_PST_DRX_IDX_CFG(0),
		.fc_reg = m->qdma.fc_th, .hred_reg = m->qdma.hred,
		.fc = FC_THRES_DROP_MODE | FC_THRES_DROP_EN | FC_THRES_MIN,
		.q_glo = m->qdma.glo_cfg, .p_glo = m->pdma.glo_cfg,
		.q_set = MTK_TX_DMA_EN | MTK_RX_DMA_EN | MTK_TX_BT_32DWORDS |
			 MTK_NDP_CO_PRO | MTK_RX_2B_OFFSET | MTK_TX_WB_DDONE |
			 (v2 ? MTK_MUTLI_CNT | MTK_RESV_BUF | MTK_WCOMP_EN |
			       MTK_DMAD_WR_WDONE | MTK_CHK_DDONE_EN : MTK_RX_BT_32DWORDS),
		.q_clr = v2 ? MTK_RESV_BUF_MASK : 0,
		.p_qset = MTK_RX_DMA_EN | (NET_IP_ALIGN == 2 ? MTK_RX_2B_OFFSET : 0) |
			  MTK_RX_BT_32DWORDS | MTK_MULTI_EN,
		.p_set = MTK_TX_WB_DDONE | MTK_TX_DMA_EN | MTK_RX_DMA_EN |
			 MTK_MULTI_EN | MTK_PDMA_SIZE_8DWORDS,
	};
}

int fe_os_dma_wait_init(struct mtk_eth *eth, u32 reg)
{
	int ret;
	u32 val;

	ret = readx_poll_timeout_atomic(__raw_readl, eth->base + reg, val,
				!(val & (MTK_RX_DMA_BUSY | MTK_TX_DMA_BUSY)),
				5, MTK_DMA_BUSY_TIMEOUT_US);
	if (ret)
		dev_err(eth->dev, "DMA init timeout\n");
	return ret;
}

void fe_os_dma_disable(struct mtk_eth *eth, u32 reg)
{
	spin_lock_bh(&eth->page_lock);
	/* Block a sender already waiting for page_lock, even if its netdev
	 * still advertises RUNNING during an internal XDP/domain restart.
	 * Close drains TX NAPI before this point, so no completion can add
	 * credits back. This does not substitute for checking TX admission
	 * before taking a ring snapshot.
	 */
	atomic_set(&eth->tx_ring.free_count, 0);
	mtk_m32(eth, MTK_TX_WB_DDONE | MTK_RX_DMA_EN | MTK_TX_DMA_EN, 0, reg);
	spin_unlock_bh(&eth->page_lock);
}

bool fe_os_dma_busy(struct mtk_eth *eth, u32 reg)
{
	/* Ordered read: a positive idle result can transition to CPU
	 * reads of the coherent descriptors followed by unmap and free.
	 */
	return readl(eth->base + reg) & (MTK_TX_DMA_BUSY | MTK_RX_DMA_BUSY);
}

void fe_os_dma_sleep(void)
{
	msleep(20);
}

void fe_os_dma_publish(void)
{
	wmb();
}

bool fe_os_dma_fq_ring(struct mtk_eth *eth, bool sram, u32 bytes, u64 *phys)
{
	if (sram)
		eth->scratch_ring = eth->sram_base;
	else
		eth->scratch_ring = dma_alloc_coherent(eth->dma_dev, bytes,
						       &eth->phy_scratch_ring, GFP_KERNEL);
	*phys = eth->phy_scratch_ring;
	return eth->scratch_ring != NULL;
}

void fe_os_dma_fq_destroy(struct mtk_eth *eth, bool sram, u32 bytes)
{
	if (eth->scratch_ring && !sram) {
		dma_free_coherent(fe_dma_device(eth), bytes, eth->scratch_ring, eth->phy_scratch_ring);
		eth->phy_scratch_ring = 0;
	}
	eth->scratch_ring = NULL;
}

bool fe_os_dma_fq_map(struct mtk_eth *eth, u32 chunk, u32 bytes, u64 *output)
{
	void *p = kzalloc(bytes, GFP_KERNEL);
	dma_addr_t addr;

	if (!p)
		return false;
	addr = dma_map_single(eth->dma_dev, p, bytes, DMA_FROM_DEVICE);
	if (dma_mapping_error(eth->dma_dev, addr)) {
		kfree(p);
		return false;
	}
	eth->scratch_head[chunk] = p;
	eth->fe_fq_map[chunk] = addr;
	*output = addr;
	return true;
}

void fe_os_dma_fq_unmap(struct mtk_eth *eth, u32 chunk, u32 bytes)
{
	if (!eth->scratch_head[chunk])
		return;
	dma_unmap_single(fe_dma_device(eth), eth->fe_fq_map[chunk], bytes, DMA_FROM_DEVICE);
	kfree(eth->scratch_head[chunk]);
	eth->scratch_head[chunk] = NULL;
}

void fe_os_dma_fq_slot(struct mtk_eth *eth, u32 offset, u64 addr, u32 next)
{
	struct mtk_tx_dma_v2 *d = eth->scratch_ring + offset;

	d->txd1 = addr;
	d->txd2 = next;
	d->txd3 = TX_DMA_PLEN0(MTK_QDMA_PAGE_SIZE);
	if (MTK_HAS_CAPS(eth->soc->caps, MTK_36BIT_DMA))
		d->txd3 |= TX_DMA_PREP_ADDR64(addr);
	d->txd4 = 0;
	if (mtk_is_netsys_v2_or_greater(eth))
		d->txd5 = d->txd6 = d->txd7 = d->txd8 = 0;
}

bool fe_os_dma_tx_alloc(struct mtk_eth *eth, bool sram, u32 count,
		       u32 bytes, u32 sram_offset, u64 *phys)
{
	struct mtk_tx_ring *r = &eth->tx_ring;

	r->dma_size = count;
	r->buf = kcalloc(count, sizeof(*r->buf), GFP_KERNEL);
	if (!r->buf)
		return false;
	if (sram) {
		r->dma = eth->sram_base + sram_offset;
		r->phys = eth->phy_scratch_ring + sram_offset;
	} else {
		r->dma = dma_alloc_coherent(eth->dma_dev, bytes, &r->phys, GFP_KERNEL);
	}
	*phys = r->phys;
	return r->dma != NULL;
}

bool fe_os_dma_pdma_tx_alloc(struct mtk_eth *eth, u32 bytes, u64 *phys)
{
	struct mtk_tx_ring *r = &eth->tx_ring;

	r->dma_pdma = dma_alloc_coherent(eth->dma_dev, bytes, &r->phys_pdma, GFP_KERNEL);
	*phys = r->phys_pdma;
	return r->dma_pdma != NULL;
}

void fe_os_dma_tx_slot(struct mtk_eth *eth, u32 offset, u32 next)
{
	struct mtk_tx_dma_v2 *d = eth->tx_ring.dma + offset;

	d->txd2 = next;
	d->txd3 = TX_DMA_LS0 | TX_DMA_OWNER_CPU;
	d->txd4 = 0;
	if (mtk_is_netsys_v2_or_greater(eth))
		d->txd5 = d->txd6 = d->txd7 = d->txd8 = 0;
}

void fe_os_dma_pdma_tx_slot(struct mtk_eth *eth, u32 idx)
{
	eth->tx_ring.dma_pdma[idx].txd2 = TX_DMA_DESP2_DEF;
	eth->tx_ring.dma_pdma[idx].txd4 = 0;
}

void fe_os_dma_tx_finalize(struct mtk_eth *eth, u32 last_offset)
{
	struct mtk_tx_ring *r = &eth->tx_ring;

	atomic_set(&r->free_count, r->dma_size - 2);
	r->next_free = r->dma;
	r->last_free = r->dma + last_offset;
	r->last_free_ptr = r->phys + last_offset;
	r->thresh = MAX_SKB_FRAGS;
}

u32 fe_os_dma_tx_slots(struct mtk_eth *eth)
{
	return eth->tx_ring.dma_size;
}

u32 fe_os_dma_rx_slots(struct mtk_rx_ring *r)
{
	return r->dma_size;
}

void fe_os_dma_tx_release_slot(struct mtk_eth *eth, u32 idx)
{
	if (eth->tx_ring.buf)
		mtk_tx_unmap(eth, &eth->tx_ring.buf[idx], NULL, false);
}

void fe_os_dma_tx_destroy(struct mtk_eth *eth, bool sram, u32 bytes)
{
	struct mtk_tx_ring *r = &eth->tx_ring;

	kfree(r->buf);
	r->buf = NULL;
	if (r->dma && !sram)
		dma_free_coherent(fe_dma_device(eth), bytes, r->dma, r->phys);
	r->dma = NULL;
	if (r->dma_pdma)
		dma_free_coherent(fe_dma_device(eth), bytes, r->dma_pdma, r->phys_pdma);
	r->dma_pdma = NULL;
	r->next_free = NULL;
	r->last_free = NULL;
	r->last_free_ptr = 0;
	r->dma_size = 0;
}

void *fe_os_dma_netdev(struct mtk_eth *eth, u32 idx)
{
	return eth->netdev[idx];
}

void fe_os_dma_reset_queue(struct net_device *dev, u32 queue)
{
	netdev_tx_reset_subqueue(dev, queue);
}

static struct mtk_rx_ring *rx_ring(struct mtk_eth *eth, u32 ring, bool qdma)
{
	return qdma ? &eth->rx_ring_qdma : &eth->rx_ring[ring];
}

static int frag_size(int mtu)
{
	mtu = max(mtu, MTK_MAX_RX_LENGTH_2K - MTK_RX_ETH_HLEN);
	return SKB_DATA_ALIGN(MTK_RX_HLEN + mtu) +
	       SKB_DATA_ALIGN(sizeof(struct skb_shared_info));
}

void *fe_os_dma_lro_frag(gfp_t gfp)
{
	return (void *)__get_free_pages(gfp | __GFP_COMP | __GFP_NOWARN,
					get_order(frag_size(MTK_MAX_LRO_RX_LENGTH)));
}

void *fe_os_dma_pool_get(struct page_pool *pp, dma_addr_t *dma_addr, gfp_t gfp)
{
	struct page *page = page_pool_alloc_pages(pp, gfp | __GFP_NOWARN);

	if (!page)
		return NULL;
	*dma_addr = page_pool_get_dma_addr(page) + MTK_PP_HEADROOM;
	return page_address(page);
}

void fe_os_dma_pool_put(void *pool, void *data, bool napi)
{
	page_pool_put_full_page(pool, virt_to_head_page(data), napi);
}

void fe_os_dma_frag_put(void *data)
{
	skb_free_frag(data);
}

void *fe_os_dma_pool(struct mtk_rx_ring *ring)
{
	return ring->page_pool;
}

int fe_os_dma_rx_alloc_table(struct mtk_eth *eth, u32 ring, bool qdma,
			     bool lro, u32 count)
{
	struct mtk_rx_ring *r = rx_ring(eth, ring, qdma);

	r->dma_size = count;
	r->frag_size = frag_size(lro ? MTK_MAX_LRO_RX_LENGTH : ETH_DATA_LEN);
	r->buf_size = r->frag_size - NET_SKB_PAD - NET_IP_ALIGN -
		      SKB_DATA_ALIGN(sizeof(struct skb_shared_info));
	r->data = kcalloc(count, sizeof(*r->data), GFP_KERNEL);
	return r->data ? 0 : -ENOMEM;
}

int fe_os_dma_rx_pool_create(struct mtk_eth *eth, u32 ring, bool qdma, u32 count)
{
	struct mtk_rx_ring *r = rx_ring(eth, ring, qdma);
	struct page_pool_params params = {
		.order = 0, .flags = PP_FLAG_DMA_MAP | PP_FLAG_DMA_SYNC_DEV,
		.pool_size = count, .nid = NUMA_NO_NODE, .dev = eth->dma_dev,
		.offset = MTK_PP_HEADROOM, .max_len = MTK_PP_MAX_BUF_SIZE,
		.dma_dir = rcu_access_pointer(eth->prog) ? DMA_BIDIRECTIONAL : DMA_FROM_DEVICE,
	};
	struct page_pool *pp = page_pool_create(&params);

	if (IS_ERR(pp))
		return PTR_ERR(pp);
	r->page_pool = pp;
	return 0;
}

int fe_os_dma_rxq_register(struct mtk_eth *eth, u32 ring, bool qdma)
{
	struct mtk_rx_ring *r = rx_ring(eth, ring, qdma);

	return __xdp_rxq_info_reg(&r->xdp_q, eth->dummy_dev, ring,
				 eth->rx_napi.napi_id, PAGE_SIZE);
}

int fe_os_dma_rxq_set_pool(struct mtk_eth *eth, u32 ring, bool qdma)
{
	struct mtk_rx_ring *r = rx_ring(eth, ring, qdma);

	return xdp_rxq_info_reg_mem_model(&r->xdp_q, MEM_TYPE_PAGE_POOL, r->page_pool);
}

bool fe_os_dma_rx_alloc_desc(struct mtk_eth *eth, u32 ring, bool qdma,
			     u32 bytes, bool sram, u32 offset, u64 *phys)
{
	struct mtk_rx_ring *r = rx_ring(eth, ring, qdma);

	if (sram) {
		r->dma = eth->tx_ring.dma + offset;
		r->phys = eth->tx_ring.phys + offset;
	} else {
		r->dma = dma_alloc_coherent(eth->dma_dev, bytes, &r->phys, GFP_KERNEL);
	}
	*phys = r->phys;
	return r->dma != NULL;
}

void *fe_os_dma_rx_pool_slot(struct mtk_eth *eth, u32 ring, bool qdma, u64 *phys)
{
	dma_addr_t addr;
	void *p = fe_os_dma_pool_get(rx_ring(eth, ring, qdma)->page_pool, &addr, GFP_KERNEL);

	if (p)
		*phys = addr;
	return p;
}

bool fe_os_dma_rx_needs_large_frag(struct mtk_eth *eth, u32 ring, bool qdma)
{
	return rx_ring(eth, ring, qdma)->frag_size > PAGE_SIZE;
}

void *fe_os_dma_rx_alloc_frag(struct mtk_eth *eth, u32 ring, bool qdma)
{
	return netdev_alloc_frag(rx_ring(eth, ring, qdma)->frag_size);
}

bool fe_os_dma_rx_map(struct mtk_eth *eth, u32 ring, bool qdma, void *p, u64 *phys)
{
	struct mtk_rx_ring *r = rx_ring(eth, ring, qdma);
	dma_addr_t addr = dma_map_single(eth->dma_dev, p + NET_SKB_PAD + eth->ip_align,
					r->buf_size, DMA_FROM_DEVICE);

	if (dma_mapping_error(eth->dma_dev, addr))
		return false;
	*phys = addr;
	return true;
}

void fe_os_dma_rx_slot(struct mtk_eth *eth, u32 ring, bool qdma, u32 idx,
		       u64 phys, void *p)
{
	struct mtk_rx_ring *r = rx_ring(eth, ring, qdma);
	struct mtk_rx_dma_v2 *d = r->dma + RX_DESC_OFS(eth, idx);

	r->data[idx] = p;
	d->rxd1 = phys;
	d->rxd2 = MTK_HAS_CAPS(eth->soc->caps, MTK_SOC_MT7628) ?
		RX_DMA_LSO : RX_DMA_PREP_PLEN0(r->buf_size);
	if (MTK_HAS_CAPS(eth->soc->caps, MTK_36BIT_DMA))
		d->rxd2 |= RX_DMA_PREP_ADDR64(phys);
	d->rxd3 = d->rxd4 = 0;
	if (mtk_is_netsys_v3_or_greater(eth))
		d->rxd5 = d->rxd6 = d->rxd7 = d->rxd8 = 0;
}

void fe_os_dma_rx_finalize(struct mtk_eth *eth, u32 ring, bool qdma, u32 ptr)
{
	struct mtk_rx_ring *r = rx_ring(eth, ring, qdma);

	r->calc_idx_update = false;
	r->calc_idx = r->dma_size - 1;
	r->crx_idx_reg = ptr;
}

void *fe_os_dma_rx_take_slot(struct mtk_eth *eth, u32 ring, bool qdma, u32 idx)
{
	struct mtk_rx_ring *r = rx_ring(eth, ring, qdma);
	void *p;

	if (!r->data)
		return NULL;
	p = r->data[idx];
	r->data[idx] = NULL;
	return p;
}

void fe_os_dma_rx_unmap(struct mtk_eth *eth, u32 ring, bool qdma, u32 idx)
{
	struct mtk_rx_ring *r = rx_ring(eth, ring, qdma);
	struct mtk_rx_dma *d = r->dma + RX_DESC_OFS(eth, idx);
	u64 phys = d->rxd1;

	if (MTK_HAS_CAPS(eth->soc->caps, MTK_36BIT_DMA))
		phys |= RX_DMA_GET_ADDR64(d->rxd2);
	dma_unmap_single(fe_dma_device(eth), phys, r->buf_size, DMA_FROM_DEVICE);
}

struct mtk_rx_ring *fe_os_dma_rx_ring(struct mtk_eth *eth, u32 ring, bool qdma)
{
	return rx_ring(eth, ring, qdma);
}

void fe_os_dma_rx_destroy(struct mtk_eth *eth, u32 ring, bool qdma, bool sram, u32 bytes)
{
	struct mtk_rx_ring *r = rx_ring(eth, ring, qdma);

	kfree(r->data);
	r->data = NULL;
	if (r->dma && !sram)
		dma_free_coherent(fe_dma_device(eth), bytes, r->dma, r->phys);
	r->dma = NULL;
	r->dma_size = 0;
	if (xdp_rxq_info_is_reg(&r->xdp_q))
		xdp_rxq_info_unreg(&r->xdp_q);
	if (r->page_pool)
		page_pool_destroy(r->page_pool);
	r->page_pool = NULL;
}

void *fe_os_dma_alloc_lro_process(void)
{
	return fe_os_dma_lro_frag(GFP_KERNEL);
}

void fe_os_dma_lro_config(struct fe_lro_config *cfg)
{
	*cfg = (struct fe_lro_config) {
		.dw1 = MTK_LRO_CTRL_DW1_CFG(0), .dw2 = MTK_LRO_CTRL_DW2_CFG(0),
		.dw3 = MTK_LRO_CTRL_DW3_CFG(0),
		.ring_stride = MTK_LRO_CTRL_DW1_CFG(1) - MTK_LRO_CTRL_DW1_CFG(0),
		.val1 = MTK_RING_AGE_TIME_L,
		.val2 = MTK_RING_AUTO_LERAN_MODE | MTK_RING_VLD | MTK_RING_AGE_TIME_H |
				MTK_RING_MAX_AGG_TIME | MTK_RING_MAX_AGG_CNT_L,
		.val3 = MTK_RING_MAX_AGG_CNT_H,
		.ctrl0 = MTK_PDMA_LRO_CTRL_DW0, .ctrl2 = MTK_PDMA_LRO_CTRL_DW2,
		.ctrl3 = MTK_PDMA_LRO_CTRL_DW3,
		.score = MTK_PDMA_LRO_ALT_SCORE_DELTA, .timer = MTK_PDMA_LRO_ALT_REFRESH_TIMER,
		.val_ctrl0 = MTK_L3_CKS_UPD_EN | MTK_LRO_ALT_PKT_CNT_MODE | MTK_LRO_EN,
		.val_ctrl2 = MTK_HW_LRO_BW_THRE,
		.val_ctrl3 = MTK_ADMA_MODE | (MTK_HW_LRO_MAX_AGG_CNT & 0xff) | MTK_LRO_MIN_RXD_SDL,
		.val_score = MTK_HW_LRO_REPLACE_DELTA,
		.val_timer = (MTK_HW_LRO_TIMER_UNIT << 16) | MTK_HW_LRO_REFRESH_TIME,
		.relinquish = MTK_LRO_RING_RELINQUISH_REQ, .busy = MTK_LRO_RING_RELINQUISH_DONE,
		.enabled = MTK_LRO_EN,
	};
}

bool fe_os_dma_has_pool(struct mtk_eth *eth)
{
	return mtk_is_netsys_v2_or_greater(eth);
}
