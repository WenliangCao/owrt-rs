// SPDX-License-Identifier: GPL-2.0-only
#include "fe.h"
#include "tx.h"
#include <linux/if_vlan.h>
#include <linux/ip.h>
#include <linux/ipv6.h>
#include <linux/tcp.h>
#include <net/checksum.h>
#include <net/gso.h>
#include <net/page_pool/helpers.h>

void fe_os_tx_ring(struct mtk_eth *eth, struct fe_tx_ring *out)
{
	const struct mtk_soc_data *soc = eth->soc;
	struct mtk_tx_ring *ring = &eth->tx_ring;
	bool qdma = MTK_HAS_CAPS(soc->caps, MTK_QDMA);

	*out = (struct fe_tx_ring){
		ring->dma, ring->dma_pdma, ring->phys, ring->dma_size,
		soc->tx.desc_shift, soc->tx.dma_max_len, soc->tx.dma_len_offset,
		soc->version, qdma, MTK_HAS_CAPS(soc->caps, MTK_36BIT_DMA),
		qdma ? soc->reg_map->qdma.ctx_ptr : MT7628_TX_CTX_IDX0,
		soc->reg_map->qdma.crx_ptr,
		qdma ? soc->reg_map->qdma.drx_ptr : MT7628_TX_DTX_IDX0,
	};
}

void fe_os_tx_packet(struct sk_buff *skb, struct fe_tx_packet *p)
{
	struct skb_shared_info *s = skb_shinfo(skb);

	*p = (struct fe_tx_packet){
		.next = skb->next, .children = s->frag_list,
		.head = skb_headlen(skb), .count = s->nr_frags,
		.queue = skb_get_queue_mapping(skb), .len = skb->len,
		.vlan = skb_vlan_tag_get(skb),
		.flags = (skb_is_gso(skb) ? FE_TX_GSO : 0) |
			(s->gso_type & SKB_GSO_FRAGLIST ? FE_TX_FRAGLIST : 0) |
			(s->gso_type & SKB_GSO_TCPV4 ? FE_TX_TCP4 : 0) |
			(s->gso_type & SKB_GSO_TCPV6 ? FE_TX_TCP6 : 0) |
			(skb->ip_summed == CHECKSUM_PARTIAL ? FE_TX_CSUM : 0) |
			(skb_vlan_tag_present(skb) ? FE_TX_VLAN : 0) |
			(skb->encapsulation ? FE_TX_ENCAP : 0),
	};
}

void fe_os_tx_dev(struct net_device *dev, struct mtk_eth **eth,
		  u32 *id, u32 *dsa, u32 *queues)
{
	struct mtk_mac *mac = netdev_priv(dev);

	*eth = mac->hw;
	*id = mac->id;
	*dsa = netdev_uses_dsa(dev);
	*queues = dev->num_tx_queues;
}

u32 fe_os_tx_frag_size(struct sk_buff *skb, u32 i)
{
	return skb_frag_size(&skb_shinfo(skb)->frags[i]);
}

void fe_os_tx_lock(struct mtk_eth *eth) { spin_lock(&eth->page_lock); }
void fe_os_tx_unlock(struct mtk_eth *eth) { spin_unlock(&eth->page_lock); }
bool fe_os_tx_active(struct mtk_eth *eth, u32 mac)
{
	lockdep_assert_held(&eth->page_lock);
	return mac < MTK_MAX_DEVS && (READ_ONCE(eth->fe_active) & BIT(mac)) &&
	       !test_bit(MTK_RESETTING, &eth->state);
}
u32 fe_os_tx_space(struct mtk_eth *eth) { return atomic_read(&eth->tx_ring.free_count); }
u32 fe_os_tx_threshold(struct mtk_eth *eth) { return eth->tx_ring.thresh; }
void fe_os_tx_stop(struct net_device *dev) { netif_tx_stop_all_queues(dev); }

bool fe_os_tx_vlan_needs_push(struct sk_buff *skb)
{
	return !eth_proto_is_802_3(eth_hdr(skb)->h_proto);
}
struct sk_buff *fe_os_tx_vlan_push(struct sk_buff *skb)
{
	return __vlan_hwaccel_push_inside(skb);
}

void fe_os_tx_drop(struct net_device *dev, struct sk_buff *skb)
{
	dev->stats.tx_dropped++;
	if (skb)
		dev_kfree_skb_any(skb);
}

u32 fe_os_tx_tcp_headers(struct sk_buff *skb) { return skb_tcp_all_headers(skb); }
u32 fe_os_tx_page_len(struct sk_buff *skb) { return skb_pagelen(skb); }
u32 fe_os_tx_gso_size(struct sk_buff *skb) { return skb_shinfo(skb)->gso_size; }

bool fe_os_tx_mss(struct sk_buff *skb)
{
	if (skb_cow_head(skb, 0))
		return false;
	tcp_hdr(skb)->check = htons(skb_shinfo(skb)->gso_size);
	return true;
}

bool fe_os_tx_segment(struct net_device *dev, struct sk_buff **skb)
{
	struct sk_buff *segs = skb_gso_segment(*skb, dev->features & ~NETIF_F_ALL_TSO);

	if (IS_ERR(segs))
		return false;
	if (segs) {
		consume_skb(*skb);
		*skb = segs;
	}
	return true;
}

bool fe_os_tx_linearize(struct sk_buff *skb) { return !skb_linearize(skb); }
void fe_os_tx_unlink(struct sk_buff *skb) { skb_mark_not_on_list(skb); }
u32 fe_os_tx_queue(struct sk_buff *skb) { return skb_get_queue_mapping(skb); }
void fe_os_tx_full_log(struct mtk_eth *eth, struct net_device *dev)
{
	netif_err(eth, tx_queued, dev, "Tx Ring full when queue awake!\n");
}
void fe_os_tx_gso_log(struct mtk_eth *eth, struct net_device *dev)
{
	netif_warn(eth, tx_err, dev, "GSO expand head fail.\n");
}

void *fe_os_tx_next(struct mtk_eth *eth) { return eth->tx_ring.next_free; }
void *fe_os_tx_last(struct mtk_eth *eth) { return smp_load_acquire(&eth->tx_ring.last_free); }
void *fe_os_tx_buf(struct mtk_eth *eth, u32 index) { return &eth->tx_ring.buf[index]; }
void fe_os_tx_clear(void *buf) { memset(buf, 0, sizeof(struct mtk_tx_buf)); }
void fe_os_tx_dma_rmb(void) { dma_rmb(); }

void fe_os_tx_record(struct mtk_tx_buf *buf, u64 addr, u32 length, bool second)
{
	if (second) {
		dma_unmap_addr_set(buf, dma_addr1, addr);
		dma_unmap_len_set(buf, dma_len1, length);
	} else {
		dma_unmap_addr_set(buf, dma_addr0, addr);
		dma_unmap_len_set(buf, dma_len0, length);
	}
}

void fe_os_tx_mark(struct mtk_tx_buf *buf, void *data, u32 kind, u32 mac)
{
	buf->type = kind;
	buf->mac_id = mac;
	WRITE_ONCE(buf->data, data);
}

void fe_os_tx_slot(struct mtk_tx_buf *buf, struct fe_tx_slot *s)
{
	s->data = READ_ONCE(buf->data);
	s->kind = buf->type;
	s->mac = buf->mac_id;
}

void fe_os_tx_release_map(struct mtk_eth *eth, struct mtk_tx_buf *buf, bool second)
{
	u32 len = second ? dma_unmap_len(buf, dma_len1) : dma_unmap_len(buf, dma_len0);
	dma_addr_t addr = second ? dma_unmap_addr(buf, dma_addr1) : dma_unmap_addr(buf, dma_addr0);

	if (len)
		dma_unmap_page(fe_dma_device(eth), addr, len, DMA_TO_DEVICE);
	fe_os_tx_record(buf, 0, 0, second);
}

void fe_os_tx_return_skb(struct sk_buff *skb, bool napi)
{
	if (napi)
		napi_consume_skb(skb, napi);
	else
		dev_kfree_skb_any(skb);
}

void fe_os_tx_return_xdp(struct xdp_frame *frame, struct xdp_frame_bulk *bq)
{
	if (bq)
		xdp_return_frame_bulk(frame, bq);
	else
		xdp_return_frame(frame);
}

bool fe_os_tx_map_skb(struct mtk_eth *eth, struct sk_buff *skb, int frag,
		      int offset, u32 len, u64 *address)
{
	dma_addr_t addr;
	if (frag < 0) {
		void *data = skb->data + offset;
		addr = dma_map_page(eth->dma_dev, virt_to_page(data),
				    offset_in_page(data), len, DMA_TO_DEVICE);
	}
	else
		addr = skb_frag_dma_map(eth->dma_dev, &skb_shinfo(skb)->frags[frag],
				       offset, len, DMA_TO_DEVICE);
	*address = addr;
	return !dma_mapping_error(eth->dma_dev, addr);
}

void fe_os_tx_publish(struct mtk_eth *eth, void *next, u32 count)
{
	eth->tx_ring.next_free = next;
	atomic_sub(count, &eth->tx_ring.free_count);
	wmb();
}

bool fe_os_tx_sent(struct net_device *dev, struct sk_buff *skb, u32 queue, u32 len)
{
	struct netdev_queue *txq = netdev_get_tx_queue(dev, queue);

	netdev_tx_sent_queue(txq, len);
	skb_tx_timestamp(skb);
	return netif_xmit_stopped(txq) || !netdev_xmit_more();
}

bool fe_os_tx_rewrite_head(struct sk_buff *skb, struct sk_buff *cur,
			   u32 header, bool v4)
{
	struct tcphdr *th, *src;
	if (skb_cow_head(cur, header))
		return false;
	memcpy(cur->data - header, skb->data, skb_network_offset(skb));
	th = tcp_hdr(cur);
	src = tcp_hdr(skb);
	if (v4) {
		struct iphdr *ip = ip_hdr(cur), *orig = ip_hdr(skb);
		if (ip->saddr != orig->saddr) {
			inet_proto_csum_replace4(&th->check, skb, ip->saddr, orig->saddr, true);
			csum_replace4(&ip->check, ip->saddr, orig->saddr);
			ip->saddr = orig->saddr;
		}
		if (ip->daddr != orig->daddr) {
			inet_proto_csum_replace4(&th->check, skb, ip->daddr, orig->daddr, true);
			csum_replace4(&ip->check, ip->daddr, orig->daddr);
			ip->daddr = orig->daddr;
		}
	} else {
		struct ipv6hdr *ip = ipv6_hdr(cur), *orig = ipv6_hdr(skb);
		if (!ipv6_addr_equal(&ip->saddr, &orig->saddr)) {
			inet_proto_csum_replace16(&th->check, skb, ip->saddr.s6_addr32, orig->saddr.s6_addr32, true);
			ip->saddr = orig->saddr;
		}
		if (!ipv6_addr_equal(&ip->daddr, &orig->daddr)) {
			inet_proto_csum_replace16(&th->check, skb, ip->daddr.s6_addr32, orig->daddr.s6_addr32, true);
			ip->daddr = orig->daddr;
		}
	}
	if (th->source != src->source) {
		inet_proto_csum_replace2(&th->check, skb, th->source, src->source, false);
		th->source = src->source;
	}
	if (th->dest != src->dest) {
		inet_proto_csum_replace2(&th->check, skb, th->dest, src->dest, false);
		th->dest = src->dest;
	}
	return true;
}

void fe_os_tx_rewrite_length(struct sk_buff *skb, bool v4)
{
	u32 len = skb_pagelen(skb) - skb_network_offset(skb);
	if (v4) {
		struct iphdr *ip = ip_hdr(skb);
		__be16 new = htons(len);
		csum_replace2(&ip->check, ip->tot_len, new);
		ip->tot_len = new;
	} else {
		struct ipv6hdr *ip = ipv6_hdr(skb);
		ip->payload_len = htons(len - sizeof(*ip));
	}
}

u32 fe_os_tx_xdp_count(struct xdp_frame *f)
{
	return xdp_frame_has_frags(f) ? xdp_get_shared_info_from_frame(f)->nr_frags : 0;
}

u32 fe_os_tx_xdp_size(struct xdp_frame *f, int frag)
{
	return frag < 0 ? f->len : skb_frag_size(&xdp_get_shared_info_from_frame(f)->frags[frag]);
}

bool fe_os_tx_map_xdp(struct mtk_eth *eth, struct xdp_frame *f, int frag,
		      u32 len, bool new_map, u64 *address)
{
	dma_addr_t addr;
	void *data = frag < 0 ? f->data : skb_frag_address(&xdp_get_shared_info_from_frame(f)->frags[frag]);

	if (new_map) {
		addr = dma_map_page(eth->dma_dev, virt_to_page(data),
				    offset_in_page(data), len, DMA_TO_DEVICE);
		if (dma_mapping_error(eth->dma_dev, addr))
			return false;
	} else {
		struct page *page = virt_to_head_page(data);
		addr = page_pool_get_dma_addr(page) + (data - page_address(page));
		dma_sync_single_for_device(eth->dma_dev, addr, len, DMA_BIDIRECTIONAL);
	}
	*address = addr;
	return true;
}

void fe_os_tx_xdp_stats(struct net_device *dev, int done, int failed)
{
	struct mtk_mac *mac = netdev_priv(dev);
	struct mtk_hw_stats *stats = mac->hw_stats;
	u64_stats_update_begin(&stats->syncp);
	stats->xdp_stats.tx_xdp_xmit += done;
	stats->xdp_stats.tx_xdp_xmit_errors += failed;
	u64_stats_update_end(&stats->syncp);
}

static_assert(sizeof(struct xdp_frame_bulk) <= 256);
static_assert(__alignof__(struct xdp_frame_bulk) <= 8);
static_assert(NETDEV_TX_OK == 0 && NETDEV_TX_BUSY == 16);
static_assert(MTK_TYPE_SKB == 0 && MTK_TYPE_XDP_TX == 1 && MTK_TYPE_XDP_NDO == 2);
static_assert(MTK_DMA_DUMMY_DESC == 0xffffffff && XDP_XMIT_FLAGS_MASK == 1);
static_assert(PSE_GDM1_PORT == 1 && PSE_GDM2_PORT == 2 && PSE_GDM3_PORT == 15);

/* The allocator lookup and every batch flush share one read-side section. */
void fe_os_tx_bulk_init(struct xdp_frame_bulk *b)
{
	rcu_read_lock();
	xdp_frame_bulk_init(b);
}
void fe_os_tx_bulk_flush(struct xdp_frame_bulk *b)
{
	xdp_flush_frame_bulk(b);
	rcu_read_unlock();
}
u32 fe_os_tx_cursor(struct mtk_eth *eth, bool qdma)
{
	return qdma ? eth->tx_ring.last_free_ptr : eth->tx_ring.cpu_idx;
}
void fe_os_tx_set_cursor(struct mtk_eth *eth, bool qdma, u32 value)
{
	if (qdma)
		eth->tx_ring.last_free_ptr = value;
	else
		eth->tx_ring.cpu_idx = value;
}
void fe_os_tx_reclaim(struct mtk_eth *eth, void *desc)
{
	smp_store_release(&eth->tx_ring.last_free, desc);
	atomic_inc(&eth->tx_ring.free_count);
}

struct netdev_queue *fe_os_tx_complete(struct mtk_eth *eth, struct sk_buff *skb,
				       u32 mac, u32 *bytes)
{
	struct net_device *dev = eth->netdev[mac];
	*bytes = skb->len;
	eth->tx_packets++;
	eth->tx_bytes += *bytes;
	return dev ? netdev_get_tx_queue(dev, skb_get_queue_mapping(skb)) : NULL;
}
void fe_os_tx_bql(struct netdev_queue *q, u32 count, u32 bytes)
{
	netdev_tx_completed_queue(q, count, bytes);
}
void fe_os_tx_dim(struct mtk_eth *eth)
{
	struct dim_sample sample = {};
	dim_update_sample(eth->tx_events, eth->tx_packets, eth->tx_bytes, &sample);
	net_dim(&eth->tx_dim, sample);
}
/* NULL until this MAC's net_device has been registered. */
struct net_device *fe_os_tx_netdev(struct mtk_eth *eth, u32 index)
{
	return eth->netdev[index];
}
bool fe_os_tx_stopped(struct net_device *dev) { return netif_queue_stopped(dev); }
void fe_os_tx_wake(struct net_device *dev) { netif_tx_wake_all_queues(dev); }

static_assert(MTK_MAX_DEVS == 3);
static_assert(sizeof(struct fe_tx_ring) == 64);
static_assert(sizeof(struct fe_tx_packet) == 40);
static_assert(sizeof(struct fe_tx_slot) == 16);
