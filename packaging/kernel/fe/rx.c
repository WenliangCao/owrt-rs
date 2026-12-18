// SPDX-License-Identifier: GPL-2.0-only
/* Linux ABI and hardware access for the Rust PDMA consumer. */
#include "fe.h"
#include "dma.h"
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
static_assert(sizeof(struct fe_rx_config) == 96);
static_assert(offsetof(struct fe_rx_config, ring) == 64);
static_assert(sizeof(struct fe_rx_buffer) == 16);
/* Raw field reads only: do not copy the XDP queue or form an exclusive
 * reference to a live ring. Keep in step with Prefix in src/rx.rs.
 */
static_assert(offsetof(struct mtk_rx_ring, dma) == 0);
static_assert(offsetof(struct mtk_rx_ring, data) == 8);
static_assert(offsetof(struct mtk_rx_ring, frag_size) == 24);
static_assert(offsetof(struct mtk_rx_ring, buf_size) == 26);
static_assert(offsetof(struct mtk_rx_ring, dma_size) == 28);
static_assert(offsetof(struct mtk_rx_ring, calc_idx) == 32);
static_assert(offsetof(struct mtk_rx_ring, page_pool) == 40);
static_assert(RX_DMA_LSO == BIT(30));
static_assert(sizeof(struct fe_rx_packet) == 8);

/* The Rust decoder consumes these hardware words directly. Reject any
 * layout or metadata-format drift at build time.
 */
static_assert(MTK_MAX_DEVS == 3 && MTK_MAX_RX_RING_NUM == 4);
static_assert(MTK_RESETTING == 1);
static_assert(RX_DMA_DONE == BIT(31) && RX_DMA_SPECIAL_TAG == BIT(22));
static_assert(RX_DMA_VTAG == BIT(15));
static_assert(MTK_RXD4_SRC_PORT == GENMASK(21, 19));
static_assert(MTK_RXD5_SRC_PORT == GENMASK(29, 26));
static_assert(MTK_RXD4_FOE_ENTRY == GENMASK(13, 0));
static_assert(MTK_RXD5_FOE_ENTRY == GENMASK(14, 0));
static_assert(MTK_RXD4_PPE_CPU_REASON == GENMASK(18, 14));
static_assert(MTK_RXD5_PPE_CPU_REASON == GENMASK(22, 18));
static_assert(MTK_PPE_CPU_REASON_HIT_UNBIND_RATE_REACHED == 0xf);
static_assert(PSE_GDM1_PORT == 1 && PSE_GDM2_PORT == 2 && PSE_GDM3_PORT == 15);
static_assert(offsetof(struct mtk_rx_dma_v2, rxd5) == 16);

void fe_os_rx_config(struct mtk_eth *eth, struct fe_rx_config *cfg)
{
	u32 i;

	cfg->state = &eth->state;
	for (i = 0; i < ARRAY_SIZE(cfg->dev); ++i)
		cfg->dev[i] = eth->netdev[i];
	cfg->rings = eth->hwlro ? MTK_MAX_RX_RING_NUM : 1;
	cfg->schema = MTK_HAS_CAPS(eth->soc->caps, MTK_SOC_MT7628) ? FE_RX_LEGACY :
		      mtk_is_netsys_v3_or_greater(eth) ? FE_RX_V3 :
		      mtk_is_netsys_v1(eth) ? FE_RX_V1 : FE_RX_V2;
	cfg->stride_words = RX_DESC_OFS(eth, 1) / sizeof(u32);
	cfg->length_mask = eth->soc->rx.dma_max_len;
	cfg->length_shift = eth->soc->rx.dma_len_offset;
	cfg->csum_mask = eth->soc->rx.dma_l4_valid;
	cfg->addr_mask = 0;
	cfg->pool_limit = MTK_PP_MAX_BUF_SIZE;
#ifdef CONFIG_64BIT
	if (MTK_HAS_CAPS(eth->soc->caps, MTK_36BIT_DMA))
		cfg->addr_mask = RX_DMA_ADDR64_MASK;
#endif
	for (i = 0; i < ARRAY_SIZE(cfg->ring); ++i)
		cfg->ring[i] = &eth->rx_ring[i];
}

struct fe_rx_buffer fe_os_rx_pool_alloc(struct page_pool *pp)
{
	dma_addr_t dma;
	void *data = fe_os_dma_pool_get(pp, &dma, GFP_ATOMIC);

	return (struct fe_rx_buffer) { data, data ? dma : 0 };
}

void *fe_os_rx_frag_alloc(u32 size)
{
	return size <= PAGE_SIZE ? napi_alloc_frag(size) :
				   fe_os_dma_lro_frag(GFP_ATOMIC);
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
	dma_unmap_single(fe_dma_device(eth), dma, len, DMA_FROM_DEVICE);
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

/* Only Linux's XDP object ABI and RCU lifetime live here; Rust determines
 * the action and the buffer handoff. No XDP object on an unattached path.
 */
static noinline u32 fe_rx_run_attached(struct mtk_eth *eth,
				       struct mtk_rx_ring *ring, void *data,
				       u32 *off, u32 *length,
				       struct net_device *dev, struct bpf_prog *prog)
{
	struct mtk_mac *mac = netdev_priv(dev);
	struct mtk_hw_stats *stats = mac->hw_stats;
	struct xdp_buff xdp;
	u32 act;
	u64 *count;

	xdp_init_buff(&xdp, PAGE_SIZE, &ring->xdp_q);
	xdp_prepare_buff(&xdp, data, *off, *length, false);
	xdp_buff_clear_frags_flag(&xdp);
	act = fe_rx_xdp_action(eth, dev, &xdp, prog, bpf_prog_run_xdp(prog, &xdp));
	switch (act) {
	case XDP_PASS:
		if (unlikely(xdp.data < xdp.data_hard_start ||
			     xdp.data_end < xdp.data ||
			     xdp.data_end > xdp_data_hard_end(&xdp))) {
			*length = 0; /* caller counts and recycles malformed PASS */
		} else {
			*off = xdp.data - xdp.data_hard_start;
			*length = xdp.data_end - xdp.data;
		}
		count = &stats->xdp_stats.rx_xdp_pass;
		break;
	case XDP_REDIRECT: count = &stats->xdp_stats.rx_xdp_redirect; break;
	case XDP_TX: count = &stats->xdp_stats.rx_xdp_tx; break;
	case 5: count = &stats->xdp_stats.rx_xdp_tx_errors; break;
	default: count = &stats->xdp_stats.rx_xdp_drop; break;
	}
	if (act == XDP_DROP || act == 5)
		page_pool_put_full_page(ring->page_pool, virt_to_head_page(data), true);
	u64_stats_update_begin(&stats->syncp);
	++*count;
	u64_stats_update_end(&stats->syncp);
	return act;
}

struct sk_buff *fe_os_rx_pool_ingest(struct mtk_eth *eth,
				    struct mtk_rx_ring *ring,
				    void *data, u32 length,
				    struct net_device *dev, bool *redirect)
{
	struct page *page = virt_to_head_page(data);
	struct bpf_prog *prog;
	struct sk_buff *skb;
	u32 offset = MTK_PP_HEADROOM;

	/* Rust already checked descriptor length against the mapped envelope.
	 * Check the program under RCU for every packet, after DMA sync.
	 */
	dma_sync_single_for_cpu(eth->dma_dev,
				page_pool_get_dma_addr(page) + MTK_PP_HEADROOM,
				length, page_pool_get_dma_dir(ring->page_pool));
	rcu_read_lock();
	prog = rcu_dereference(((struct mtk_mac *)netdev_priv(dev))->fe_prog);
	if (unlikely(prog)) {
		u32 act = fe_rx_run_attached(eth, ring, data, &offset, &length, dev, prog);

		rcu_read_unlock();
		if (act != XDP_PASS) {
			if (act == XDP_REDIRECT)
				*redirect = true;
			return NULL;
		}
		if (unlikely(length < ETH_HLEN))
			goto recycle;
	} else {
		rcu_read_unlock();
	}

	skb = napi_build_skb(data, PAGE_SIZE);
	if (!skb)
		goto recycle;
	skb_reserve(skb, offset);
	skb_put(skb, length);
	skb_mark_for_recycle(skb);
	return skb;

recycle:
	fe_os_rx_drop(dev);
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
		     struct fe_rx_packet packet)
{
	u32 len = skb->len;
	u32 port = (packet.flags >> 8) & 7;

	skb->dev = dev;
	if (packet.flags & FE_RX_FOE)
		skb_set_hash(skb, jhash_1word(packet.foe, 0), PKT_HASH_TYPE_L4);
	if (packet.flags & FE_RX_CSUM)
		skb->ip_summed = CHECKSUM_UNNECESSARY;
	else
		skb_checksum_none_assert(skb);
	skb->protocol = eth_type_trans(skb, dev);

	if ((packet.flags & FE_RX_VTAG) && netdev_uses_dsa(dev) &&
	    port < ARRAY_SIZE(eth->dsa_meta) && eth->dsa_meta[port])
		skb_dst_set_noref(skb, &eth->dsa_meta[port]->dst);
	if (packet.flags & FE_RX_LEARN)
		mtk_ppe_check_skb(eth->ppe[eth->mac[mac]->ppe_idx], skb, packet.foe);
	skb_record_rx_queue(skb, 0);
	napi_gro_receive(napi, skb);
	return len;
}

void fe_os_rx_complete(struct mtk_eth *eth, u32 dirty, u32 done, u32 bytes, bool redirect)
{
	struct dim_sample sample = {};

	if (dirty) {
		/* Return every Rust-rearmed slot to DMA before DIM/redirect. */
		wmb();
		do {
			unsigned int n = __ffs(dirty);
			struct mtk_rx_ring *ring = &eth->rx_ring[n];

			mtk_w32(eth, ring->calc_idx, ring->crx_idx_reg);
			dirty &= dirty - 1;
		} while (dirty);
	}

	eth->rx_packets += done;
	eth->rx_bytes += bytes;
	dim_update_sample(eth->rx_events, eth->rx_packets, eth->rx_bytes, &sample);
	net_dim(&eth->rx_dim, sample);
	if (redirect)
		xdp_do_flush();
}
