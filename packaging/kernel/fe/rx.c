// SPDX-License-Identifier: GPL-2.0-only
/* Linux ABI and hardware access for the Rust PDMA consumer. */
#include "fe.h"
#include "rx.h"
#include <linux/bitfield.h>
#include <linux/filter.h>
#include <linux/jhash.h>
#include <net/checksum.h>
#include <net/dst_metadata.h>
#include <net/page_pool/helpers.h>
#include <trace/events/xdp.h>

static_assert(XDP_ABORTED == 0 && XDP_DROP == 1 && XDP_PASS == 2 &&
	      XDP_TX == 3 && XDP_REDIRECT == 4);
static_assert(ETH_HLEN == 14);
static_assert(MTK_MAX_RX_RING_NUM <= 32);
static_assert(sizeof(struct fe_rx_config) == 12);
static_assert(sizeof(struct fe_rx_buffer) == 16);
static_assert(sizeof(struct fe_rx_slot) == 56);
static_assert(offsetof(struct fe_rx_slot, dma) == 16);
static_assert(offsetof(struct fe_rx_slot, flags) == 52);

struct fe_rx_config fe_os_rx_config(struct mtk_eth *eth)
{
	return (struct fe_rx_config) {
		.rings = eth->hwlro ? MTK_MAX_RX_RING_NUM : 1,
		.max_macs = ARRAY_SIZE(eth->netdev),
		.schema = mtk_is_netsys_v3_or_greater(eth) ? FE_RX_V3 :
			  mtk_is_netsys_v1(eth) ? FE_RX_V1 : FE_RX_V2,
	};
}

struct mtk_rx_ring *fe_os_rx_ring(struct mtk_eth *eth, u32 ring)
{
	return &eth->rx_ring[ring];
}

bool fe_os_rx_acquire(struct mtk_eth *eth, struct mtk_rx_ring *ring,
		     struct fe_rx_slot *slot)
{
	u32 idx = NEXT_DESP_IDX(ring->calc_idx, ring->dma_size);
	struct mtk_rx_dma_v2 *rxd = ring->dma + RX_DESC_OFS(eth, idx);
	u32 ctrl = READ_ONCE(rxd->rxd2);
	u32 bank, csum, reason, foe_mask, flags = 0, source;
	bool dma36 = MTK_HAS_CAPS(eth->soc->caps, MTK_36BIT_DMA);

	if (!(ctrl & RX_DMA_DONE))
		return false;

	/* DONE establishes ownership; do not speculate metadata or packet reads
	 * ahead of it. Streaming payload on a page pool still needs DMA sync.
	 */
	dma_rmb();
	if (mtk_is_netsys_v3_or_greater(eth)) {
		bank = READ_ONCE(rxd->rxd5);
		csum = READ_ONCE(rxd->rxd3);
		reason = FIELD_GET(MTK_RXD5_PPE_CPU_REASON, bank);
		foe_mask = MTK_RXD5_FOE_ENTRY;
		switch (RX_DMA_GET_SPORT_V2(bank)) {
		case PSE_GDM1_PORT: source = FE_RX_GDM1; break;
		case PSE_GDM2_PORT: source = FE_RX_GDM2; break;
		case PSE_GDM3_PORT: source = FE_RX_GDM3; break;
		default: source = 0; break;
		}
	} else {
		bank = READ_ONCE(rxd->rxd4);
		csum = bank;
		reason = FIELD_GET(MTK_RXD4_PPE_CPU_REASON, bank);
		foe_mask = MTK_RXD4_FOE_ENTRY;
		source = MTK_HAS_CAPS(eth->soc->caps, MTK_SOC_MT7628) ||
			 (bank & RX_DMA_SPECIAL_TAG) ? 1 : RX_DMA_GET_SPORT(bank);
	}
	if ((bank & foe_mask) != foe_mask)
		flags |= FE_RX_FOE;
	if (csum & eth->soc->rx.dma_l4_valid)
		flags |= FE_RX_CSUM;
	if (reason == MTK_PPE_CPU_REASON_HIT_UNBIND_RATE_REACHED)
		flags |= FE_RX_LEARN;
	if (mtk_is_netsys_v1(eth) && (ctrl & RX_DMA_VTAG))
		flags |= FE_RX_VTAG;

	*slot = (struct fe_rx_slot){
		.data = ring->data[idx],
		.pool = ring->page_pool,
		.dma = READ_ONCE(rxd->rxd1) | (dma36 ? RX_DMA_GET_ADDR64(ctrl) : 0),
		.idx = idx,
		.length = RX_DMA_GET_PLEN0(ctrl),
		.capacity = ring->buf_size,
		.frag_size = ring->frag_size,
		.source = source,
		.foe = bank & foe_mask,
		.dsa_port = (flags & FE_RX_VTAG) ?
			    RX_DMA_VPID(READ_ONCE(rxd->rxd3)) & GENMASK(2, 0) : 0,
		.flags = flags,
	};
	return true;
}

struct net_device *fe_os_rx_dev(struct mtk_eth *eth, u32 mac)
{
	/* A reset can begin between packets, so do not cache it per poll. */
	if (unlikely(test_bit(MTK_RESETTING, &eth->state)))
		return NULL;
	return eth->netdev[mac];
}

bool fe_os_rx_pool_alloc(struct page_pool *pp, struct fe_rx_buffer *buf)
{
	dma_addr_t dma;

	buf->data = mtk_page_pool_get_buff(pp, &dma, GFP_ATOMIC);
	if (!buf->data)
		return false;
	buf->dma = dma;
	return true;
}

void *fe_os_rx_frag_alloc(u32 size)
{
	return size <= PAGE_SIZE ? napi_alloc_frag(size) :
				   mtk_max_lro_buf_alloc(GFP_ATOMIC);
}

bool fe_os_rx_map(struct mtk_eth *eth, void *data, u32 len, u64 *out)
{
	dma_addr_t dma = dma_map_single(eth->dma_dev,
				       data + NET_SKB_PAD + eth->ip_align,
				       len, DMA_FROM_DEVICE);

	if (dma_mapping_error(eth->dma_dev, dma))
		return false;
	*out = dma;
	return true;
}

void fe_os_rx_unmap(struct mtk_eth *eth, u64 dma, u32 len)
{
	dma_unmap_single(eth->dma_dev, dma, len, DMA_FROM_DEVICE);
}

void fe_os_rx_frag_free(void *data)
{
	skb_free_frag(data);
}

void fe_os_rx_drop(struct net_device *dev)
{
	dev->stats.rx_dropped++;
}

int fe_os_rx_redirect(struct net_device *dev, struct xdp_buff *xdp,
		      struct bpf_prog *prog)
{
	return xdp_do_redirect(dev, xdp, prog);
}

struct xdp_frame *fe_os_rx_frame(struct xdp_buff *xdp)
{
	return xdp_convert_buff_to_frame(xdp);
}

void fe_os_rx_bad_action(struct net_device *dev, struct bpf_prog *prog, u32 act)
{
	bpf_warn_invalid_xdp_action(dev, prog, act);
}

void fe_os_rx_exception(struct net_device *dev, struct bpf_prog *prog, u32 act)
{
	trace_xdp_exception(dev, prog, act);
}

struct sk_buff *fe_os_rx_pool_ingest(struct mtk_eth *eth,
				    struct mtk_rx_ring *ring,
				    const struct fe_rx_slot *slot,
				    struct net_device *dev, bool *redirect)
{
	struct page *page = virt_to_head_page(slot->data);
	struct mtk_mac *mac = netdev_priv(dev);
	struct mtk_hw_stats *stats = mac->hw_stats;
	struct bpf_prog *prog;
	struct sk_buff *skb;
	struct xdp_buff xdp;
	u32 act = XDP_PASS;
	u64 *count;

	/* buf_size describes the descriptor but page_pool maps only PAGE_SIZE;
	 * validate its separate limit before DMA sync and XDP initialization.
	 */
	if (unlikely(slot->length > MTK_PP_MAX_BUF_SIZE)) {
		fe_os_rx_drop(dev);
		goto recycle;
	}
	dma_sync_single_for_cpu(eth->dma_dev,
				page_pool_get_dma_addr(page) + MTK_PP_HEADROOM,
				slot->length, page_pool_get_dma_dir(ring->page_pool));
	xdp_init_buff(&xdp, PAGE_SIZE, &ring->xdp_q);
	xdp_prepare_buff(&xdp, slot->data, MTK_PP_HEADROOM, slot->length, false);
	xdp_buff_clear_frags_flag(&xdp);

	rcu_read_lock();
	prog = rcu_dereference(eth->prog);
	if (prog) {
		act = fe_rx_xdp_action(eth, dev, &xdp, prog, bpf_prog_run_xdp(prog, &xdp));
		switch (act) {
		case XDP_PASS: count = &stats->xdp_stats.rx_xdp_pass; break;
		case XDP_REDIRECT: count = &stats->xdp_stats.rx_xdp_redirect; break;
		case XDP_TX: count = &stats->xdp_stats.rx_xdp_tx; break;
		case 5: count = &stats->xdp_stats.rx_xdp_tx_errors; break;
		default: count = &stats->xdp_stats.rx_xdp_drop; break;
		}
		if (act == XDP_DROP || act == 5)
			page_pool_put_full_page(ring->page_pool, page, true);
		u64_stats_update_begin(&stats->syncp);
		++*count;
		u64_stats_update_end(&stats->syncp);
	}
	rcu_read_unlock();

	if (act == XDP_REDIRECT)
		*redirect = true;
	if (act != XDP_PASS)
		return NULL;

	/* XDP_PASS may change the head/tail. Don't let an edited Ethernet
	 * runt reach eth_type_trans(), which expects an Ethernet header.
	 */
	if (unlikely(xdp.data_end - xdp.data < ETH_HLEN)) {
		fe_os_rx_drop(dev);
		goto recycle;
	}
	skb = napi_build_skb(slot->data, PAGE_SIZE);
	if (!skb) {
		fe_os_rx_drop(dev);
		goto recycle;
	}
	skb_reserve(skb, xdp.data - xdp.data_hard_start);
	skb_put(skb, xdp.data_end - xdp.data);
	skb_mark_for_recycle(skb);
	return skb;

recycle:
	page_pool_put_full_page(ring->page_pool, page, true);
	return NULL;
}

struct sk_buff *fe_os_rx_skb(void *data, u32 size, u32 len)
{
	struct sk_buff *skb = napi_build_skb(data, size);

	if (skb) {
		skb_reserve(skb, NET_SKB_PAD + NET_IP_ALIGN);
		skb_put(skb, len);
	}
	return skb;
}

u32 fe_os_rx_deliver(struct napi_struct *napi, struct mtk_eth *eth,
		     struct sk_buff *skb, struct net_device *dev, u32 mac,
		     const struct fe_rx_slot *slot)
{
	u32 len = skb->len;
	u32 port = slot->dsa_port;

	skb->dev = dev;
	if (slot->flags & FE_RX_FOE)
		skb_set_hash(skb, jhash_1word(slot->foe, 0), PKT_HASH_TYPE_L4);
	if (slot->flags & FE_RX_CSUM)
		skb->ip_summed = CHECKSUM_UNNECESSARY;
	else
		skb_checksum_none_assert(skb);
	skb->protocol = eth_type_trans(skb, dev);

	if ((slot->flags & FE_RX_VTAG) && netdev_uses_dsa(dev) &&
	    port < ARRAY_SIZE(eth->dsa_meta) && eth->dsa_meta[port])
		skb_dst_set_noref(skb, &eth->dsa_meta[port]->dst);
	if (slot->flags & FE_RX_LEARN)
		mtk_ppe_check_skb(eth->ppe[eth->mac[mac]->ppe_idx], skb, slot->foe);
	skb_record_rx_queue(skb, 0);
	napi_gro_receive(napi, skb);
	return len;
}

void fe_os_rx_commit(struct mtk_eth *eth, struct mtk_rx_ring *ring,
		     const struct fe_rx_slot *slot,
		     const struct fe_rx_buffer *replacement)
{
	struct mtk_rx_dma_v2 *rxd = ring->dma + RX_DESC_OFS(eth, slot->idx);
	u64 dma = slot->dma;
	u32 ctrl;

	if (replacement) {
		dma = replacement->dma;
		ring->data[slot->idx] = replacement->data;
		WRITE_ONCE(rxd->rxd1, (u32)dma);
	}
	ctrl = MTK_HAS_CAPS(eth->soc->caps, MTK_SOC_MT7628) ?
		RX_DMA_LSO : RX_DMA_PREP_PLEN0(ring->buf_size);
	if (MTK_HAS_CAPS(eth->soc->caps, MTK_36BIT_DMA))
		ctrl |= RX_DMA_PREP_ADDR64(dma);
	WRITE_ONCE(rxd->rxd2, ctrl);
	ring->calc_idx = slot->idx;
}

void fe_os_rx_publish(struct mtk_eth *eth, u32 dirty)
{
	/* Complete all descriptor stores before returning any slot to DMA. */
	wmb();
	while (dirty) {
		unsigned int n = __ffs(dirty);
		struct mtk_rx_ring *ring = &eth->rx_ring[n];

		mtk_w32(eth, ring->calc_idx, ring->crx_idx_reg);
		dirty &= dirty - 1;
	}
}

void fe_os_rx_finish(struct mtk_eth *eth, u32 done, u32 bytes, bool redirect)
{
	struct dim_sample sample = {};

	eth->rx_packets += done;
	eth->rx_bytes += bytes;
	dim_update_sample(eth->rx_events, eth->rx_packets, eth->rx_bytes, &sample);
	net_dim(&eth->rx_dim, sample);
	if (redirect)
		xdp_do_flush();
}
