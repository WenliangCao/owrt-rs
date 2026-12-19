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

static_assert(sizeof(struct fe_rx_fast) == 80);
static_assert(sizeof(struct fe_rx_item) == 16);

bool fe_os_rx_begin(struct mtk_eth *eth, struct fe_rx_fast *fast)
{
	const struct mtk_soc_data *soc = eth->soc;
	struct mtk_rx_ring *ring = &eth->rx_ring[0];
	u32 rings = eth->hwlro ? MTK_MAX_RX_RING_NUM : 1;
	u32 desc_size = RX_DESC_OFS(eth, 1);
	u32 max_len, buf_size;

	if (unlikely(rings != 1 ||
		     MTK_HAS_CAPS(soc->caps, MTK_SOC_MT7628) ||
		     mtk_is_netsys_v1(eth) ||
		     mtk_is_netsys_v3_or_greater(eth) ||
		     MTK_HAS_CAPS(soc->caps, MTK_36BIT_DMA) ||
		     !ring->page_pool ||
		     !is_power_of_2(desc_size) ||
		     !is_power_of_2(ring->dma_size)))
		return false;

	max_len = soc->rx.dma_max_len;
	buf_size = ring->buf_size;
	fast->dma = ring->dma;
	fast->data = ring->data;
	fast->ring = ring;
	fast->dev[0] = eth->netdev[0];
	fast->dev[1] = eth->netdev[1];
	fast->dev[2] = eth->netdev[2];
	fast->state = &eth->state;
	fast->length_mask = max_len;
	fast->csum_mask = soc->rx.dma_l4_valid;
	fast->cap = min_t(u32, buf_size, MTK_PP_MAX_BUF_SIZE);
	fast->arm = (buf_size & max_len) << soc->rx.dma_len_offset;
	fast->mask = (u16)(ring->dma_size - 1);
	fast->calc = ring->calc_idx;
	fast->desc_shift = (u16)ilog2(desc_size);
	fast->length_shift = (u16)soc->rx.dma_len_offset;
	return true;
}

void fe_os_rx_config(struct mtk_eth *eth, struct fe_rx_config *cfg)
{
	u32 i;

	cfg->state = &eth->state;
	cfg->dev[0] = eth->netdev[0];
	cfg->dev[1] = eth->netdev[1];
	cfg->dev[2] = eth->netdev[2];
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
	cfg->ring[0] = &eth->rx_ring[0];
	if (unlikely(eth->hwlro)) {
		for (i = 1; i < ARRAY_SIZE(cfg->ring); ++i)
			cfg->ring[i] = &eth->rx_ring[i];
	}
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

static __always_inline u32 fe_rx_deliver_skb(struct napi_struct *napi,
					     struct mtk_eth *eth,
					     struct sk_buff *skb,
					     struct net_device *dev, u32 mac,
					     u32 foe, u32 flags, u32 len)
{
	skb->dev = dev;
	if (flags & FE_RX_FOE)
		skb_set_hash(skb, jhash_1word(foe, 0), PKT_HASH_TYPE_L4);
	if (flags & FE_RX_CSUM)
		skb->ip_summed = CHECKSUM_UNNECESSARY;
	else
		skb_checksum_none_assert(skb);
	skb->protocol = eth_type_trans(skb, dev);

	if (unlikely(flags & FE_RX_VTAG) && netdev_uses_dsa(dev)) {
		u32 port = (flags >> 8) & 7;

		if (port < ARRAY_SIZE(eth->dsa_meta) && eth->dsa_meta[port])
			skb_dst_set_noref(skb, &eth->dsa_meta[port]->dst);
	}
	if (unlikely(flags & FE_RX_LEARN))
		mtk_ppe_check_skb(eth->ppe[eth->mac[mac]->ppe_idx], skb, foe);
	skb_record_rx_queue(skb, 0);
	napi_gro_receive(napi, skb);
	return len;
}

u32 fe_os_rx_pool_batch(struct napi_struct *napi, struct mtk_eth *eth,
			struct mtk_rx_ring *ring, struct fe_rx_item *items,
			u32 count, bool *redirect)
{
	struct page_pool *pp = ring->page_pool;
	struct device *dma_dev = eth->dma_dev;
	enum dma_data_direction dir = page_pool_get_dma_dir(pp);
	bool need_sync = dma_dev_need_sync(dma_dev);
	u32 i, bytes = 0;

	for (i = 0; i < count; i++) {
		struct fe_rx_item *item = &items[i];
		void *data = item->data;
		u64 meta = item->meta;
		u32 mac = (u32)(meta >> 48) & 0xff;
		u32 length = (u32)(meta >> 32) & 0xffff;
		struct net_device *dev = eth->netdev[mac];
		struct mtk_mac *mmac = netdev_priv(dev);
		dma_addr_t dma;
		void *new_data;
		struct sk_buff *skb;

		new_data = fe_os_dma_pool_get(pp, &dma, GFP_ATOMIC);
		if (unlikely(!new_data)) {
			dev->stats.rx_dropped++;
			item->data = NULL;
			continue;
		}
		item->data = new_data;
		item->dma = dma;

		if (need_sync) {
			struct page *page = virt_to_head_page(data);

			dma_sync_single_for_cpu(dma_dev,
						page_pool_get_dma_addr(page) + MTK_PP_HEADROOM,
						length, dir);
		}
		if (unlikely(rcu_access_pointer(mmac->fe_prog))) {
			struct bpf_prog *prog;

			rcu_read_lock();
			prog = rcu_dereference(mmac->fe_prog);
			if (likely(prog)) {
				u32 xdp_off = MTK_PP_HEADROOM;
				u32 xdp_len = length;
				u32 act = fe_rx_run_attached(eth, ring, data, &xdp_off,
							     &xdp_len, dev, prog);

				rcu_read_unlock();
				if (act != XDP_PASS) {
					if (act == XDP_REDIRECT)
						*redirect = true;
					continue;
				}
				if (unlikely(xdp_len < ETH_HLEN))
					goto recycle;
				skb = napi_build_skb(data, PAGE_SIZE);
				if (unlikely(!skb))
					goto recycle;
				skb_reserve(skb, xdp_off);
				skb_put(skb, xdp_len);
				skb_mark_for_recycle(skb);
				bytes += fe_rx_deliver_skb(napi, eth, skb, dev, mac,
							   (u32)(meta & 0xffff),
							   (u32)((meta >> 16) & 0xffff),
							   xdp_len);
				continue;
			}
			rcu_read_unlock();
		}

		skb = napi_build_skb(data, PAGE_SIZE);
		if (unlikely(!skb))
			goto recycle;
		skb_reserve(skb, MTK_PP_HEADROOM);
		skb_put(skb, length);
		skb_mark_for_recycle(skb);
		bytes += fe_rx_deliver_skb(napi, eth, skb, dev, mac,
					   (u32)(meta & 0xffff),
					   (u32)((meta >> 16) & 0xffff),
					   length);
		continue;

recycle:
		dev->stats.rx_dropped++;
		page_pool_put_full_page(pp, virt_to_head_page(data), true);
	}
	return bytes;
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
	return fe_rx_deliver_skb(napi, eth, skb, dev, mac,
				 packet.foe, packet.flags, skb->len);
}

void fe_os_rx_complete(struct mtk_eth *eth, u32 dirty, u32 done, u32 bytes, bool redirect)
{
	struct dim_sample sample = {};

	if (likely(dirty == 1)) {
		struct mtk_rx_ring *ring = &eth->rx_ring[0];

		/* Return every Rust-rearmed slot to DMA before DIM/redirect. */
		wmb();
		fe_w32(eth, ring->calc_idx, ring->crx_idx_reg);
	} else if (dirty) {
		wmb();
		do {
			unsigned int n = __ffs(dirty);
			struct mtk_rx_ring *ring = &eth->rx_ring[n];

			fe_w32(eth, ring->calc_idx, ring->crx_idx_reg);
			dirty &= dirty - 1;
		} while (dirty);
	}

	eth->rx_packets += done;
	eth->rx_bytes += bytes;
	dim_update_sample(eth->rx_events, eth->rx_packets, eth->rx_bytes, &sample);
	net_dim(&eth->rx_dim, sample);
	if (unlikely(redirect))
		xdp_do_flush();
}
