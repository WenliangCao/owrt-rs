// SPDX-License-Identifier: GPL-2.0-only
/* Test-only arm64 virt late initcall with RAM-backed FE registers. The DMA API,
 * skb, BQL, and QDMA driver paths are real; descriptor completions are injected.
 * No platform-driver probe, switch, NIC, physical bus, or external traffic.
 */
#if !defined(FE_DIRECT_TEST) || defined(MODULE) || !defined(CONFIG_ARM64)
#error disposable arm64 guest builtin only
#endif
#include <linux/bitfield.h>
#include <linux/dma-mapping.h>
#include <linux/dma-map-ops.h>
#include <linux/if_vlan.h>
#include <linux/init.h>
#include <linux/jhash.h>
#include <linux/platform_device.h>
#include <linux/vmalloc.h>
#include <net/sch_generic.h>
#include <net/xdp.h>
#include "mtk_eth_soc.h"
#include "fe_direct.h"

#define Q_SLOTS 8
#define Q_CTX 0x3140
#define Q_CRX 0x3148
#define Q_DRX 0x314c
#define Q_HEAD 64
#define Q_FRAG 80

static const struct mtk_reg_map qdma_regs = {
	.qdma = { .ctx_ptr = Q_CTX, .crx_ptr = Q_CRX, .drx_ptr = Q_DRX },
};

static const struct mtk_soc_data qdma_soc = {
	.reg_map = &qdma_regs,
	/* NETSYS v2 AX3000T packet layout. In the guest, ordinary coherent
	 * RAM substitutes only for the board's physical descriptor SRAM.
	 */
	.version = 2,
	.caps = MT7981_CAPS & ~MTK_SRAM,
	.tx = { .desc_shift = 5, .dma_size = Q_SLOTS, .dma_max_len = 0xffff,
		.dma_len_offset = 8 },
};

static atomic_t qdma_freed = ATOMIC_INIT(0);
static void qdma_destroy(struct sk_buff *skb) { atomic_inc(&qdma_freed); }
static void qdma_work(struct work_struct *work) { }

static struct sk_buff *qdma_skb(u16 q, bool fragment)
{
	struct sk_buff *skb = alloc_skb(128, GFP_KERNEL);
	struct page *page;
	struct ethhdr *hdr;

	if (!skb)
		return NULL;
	hdr = skb_put_zero(skb, Q_HEAD);
	hdr->h_proto = htons(ETH_P_IP);
	skb_reset_mac_header(skb);
	skb_set_queue_mapping(skb, q);
	if (fragment) {
		page = alloc_page(GFP_KERNEL | __GFP_ZERO);
		if (!page) {
			kfree_skb(skb);
			return NULL;
		}
		skb_add_rx_frag(skb, 0, page, 0, Q_FRAG, PAGE_SIZE);
		__vlan_hwaccel_put_tag(skb, htons(ETH_P_8021Q), 0x321);
		skb->ip_summed = CHECKSUM_PARTIAL;
		skb->csum_start = skb_headroom(skb) + ETH_HLEN;
		skb->csum_offset = 2;
	}
	skb->destructor = qdma_destroy;
	return skb;
}

static int qdma_transmit(const struct net_device_ops *ops, struct net_device *dev,
			 struct sk_buff **skb, bool more)
{
	int ret;
	bool saved;

	local_bh_disable();
	saved = netdev_xmit_more();
	ret = __netdev_start_xmit(ops, *skb, dev, more);
	netdev_xmit_set_more(saved);
	local_bh_enable();
	if (ret == NETDEV_TX_OK)
		*skb = NULL;
	return ret;
}

static int qdma_poll(struct mtk_eth *eth, int budget)
{
	int ret;

	local_bh_disable();
	ret = fe_direct_tx(eth, budget);
	local_bh_enable();
	return ret;
}

static u32 qdma_address(const struct mtk_tx_ring *ring, unsigned int i)
{
	return ring->phys + i * sizeof(struct mtk_tx_dma_v2);
}

static void qdma_refill_bql(struct net_device *dev)
{
#ifdef CONFIG_BQL
	int i;

	for (i = 0; i < dev->num_tx_queues; i++) {
		struct dql *dql = &netdev_get_tx_queue(dev, i)->dql;

		dql_reset(dql);
		dql->adj_limit = 4096;
		dql->limit = 4096;
	}
#endif
}

static struct xdp_frame *qdma_xdp_frame(void)
{
	struct page *page = alloc_page(GFP_KERNEL | __GFP_ZERO);
	struct xdp_frame *f;

	if (!page)
		return NULL;
	f = page_address(page);
	f->data = (u8 *)f + XDP_PACKET_HEADROOM;
	f->headroom = XDP_PACKET_HEADROOM - sizeof(*f);
	f->len = Q_HEAD;
	f->frame_sz = PAGE_SIZE;
	f->mem.type = MEM_TYPE_PAGE_ORDER0;
	return f;
}

static int __init qdma_trial(struct device *dma, u32 *digest)
{
	const struct net_device_ops *ops = fe_direct_netdev_ops();
	struct mtk_eth *eth = kzalloc(sizeof(*eth), GFP_KERNEL);
	struct net_device *nd = alloc_etherdev_mqs(sizeof(struct mtk_mac), MTK_QDMA_NUM_QUEUES, 1);
	void *mmio = vzalloc(0x10000);
	struct sk_buff *skb = NULL;
	struct xdp_frame *frame = NULL;
	struct mtk_tx_dma_v2 *desc;
	struct mtk_tx_ring *ring;
	struct mtk_mac *mac;
	struct mtk_hw_stats stats = {};
	int err = -ENOMEM, i, first, leftover;
	u32 initial, head, observed, released;
	bool rust;
	u32 partial, expected, stable = 0;

#define NEED(expr) do { if (unlikely(!(expr))) { \
	pr_err("fe-qdma: invariant failed line %d\n", __LINE__); \
	err = -EINVAL; goto stop; } } while (0)
	if (!eth || !nd || !mmio)
		goto out;

	BUILD_BUG_ON(sizeof(*desc) != 32);
	dev_init_scheduler(nd);
	eth->soc = &qdma_soc;
	eth->base = (void __iomem *)mmio;
	eth->dev = dma;
	eth->dma_dev = dma;
	eth->netdev[1] = nd;
	eth->mac[1] = mac = netdev_priv(nd);
	mac->hw = eth;
	mac->id = 1;
	mac->hw_stats = &stats;
	u64_stats_init(&stats.syncp);
	spin_lock_init(&eth->page_lock);
	INIT_WORK(&eth->rx_dim.work, qdma_work);
	INIT_WORK(&eth->tx_dim.work, qdma_work);
	eth->tx_dim.state = DIM_MEASURE_IN_PROGRESS;
	ring = &eth->tx_ring;
	ring->dma_size = Q_SLOTS;
	ring->dma = dma_alloc_coherent(dma, sizeof(*desc) * Q_SLOTS,
				      &ring->phys, GFP_KERNEL);
	ring->buf = kcalloc(Q_SLOTS, sizeof(*ring->buf), GFP_KERNEL);
	NEED(ring->dma && ring->buf);
	desc = ring->dma;
	for (i = 0; i < Q_SLOTS; i++) {
		desc[i].txd2 = qdma_address(ring, (i + 1) % Q_SLOTS);
		desc[i].txd3 = TX_DMA_OWNER_CPU | TX_DMA_LS0;
	}
	ring->last_free = (void *)&desc[5];
	ring->next_free = (void *)&desc[6];
	ring->last_free_ptr = qdma_address(ring, 5);
	ring->thresh = 1;
	atomic_set(&ring->free_count, Q_SLOTS - 2);
	mtk_w32(eth, qdma_address(ring, 5), Q_DRX);
	mtk_w32(eth, qdma_address(ring, 6), Q_CTX);
#ifdef CONFIG_BQL
	/* Begin with credit so BQL does not force the first two doorbells.
	 * The driver still updates and completes every byte through BQL.
	 */
	for (i = 0; i < nd->num_tx_queues; i++) {
		struct dql *dql = &netdev_get_tx_queue(nd, i)->dql;

		dql->adj_limit = 4096;
		dql->limit = 4096;
	}
#endif
	netif_tx_start_all_queues(nd);
#ifdef OWRT_RUST_FE
	eth->fe_active = BIT(mac->id);
#endif
	atomic_set(&qdma_freed, 0);

	/* Three logical packets, four descriptors, wrapping 7 -> 0. */
	for (i = 0; i < 3; i++) {
		skb = qdma_skb(i, i == 1);
		NEED(skb);
		NEED(qdma_transmit(ops, nd, &skb, i != 2) == NETDEV_TX_OK);
		if (i != 2)
			NEED(mtk_r32(eth, Q_CTX) == qdma_address(ring, 6));
	}
	NEED(!nd->stats.tx_dropped && !atomic_read(&qdma_freed));
	NEED(mtk_r32(eth, Q_CTX) == qdma_address(ring, 2));
	NEED(ring->next_free == (void *)&desc[2] && atomic_read(&ring->free_count) == 2);
	NEED(ring->buf[7].data == (void *)MTK_DMA_DUMMY_DESC);
	NEED(ring->buf[6].data && ring->buf[0].data && ring->buf[1].data);
	for (i = 0; i < 4; i++) {
		unsigned int idx = (i + 6) % Q_SLOTS;
		u32 len = idx == 0 ? Q_FRAG : Q_HEAD;
		u32 queue = i >= 2 ? i - 1 : i;

		expected = (len << 8) | (idx == 7 ? 0 : TX_DMA_LS0);
		NEED(desc[idx].txd3 == expected);
		NEED(desc[idx].txd4 == (TX_DMA_SWC_V2 |
			(PSE_GDM2_PORT << TX_DMA_FPORT_SHIFT_V2) | QID_BITS_V2(queue)));
		NEED(desc[idx].txd5 == (idx == 7 ? TX_DMA_CHKSUM_V2 : 0));
		NEED(desc[idx].txd6 == (idx == 7 ? TX_DMA_INS_VLAN_V2 | 0x321 : 0));
		NEED(desc[idx].txd1 == lower_32_bits(dma_unmap_addr(&ring->buf[idx], dma_addr0)));
		NEED(dma_unmap_len(&ring->buf[idx], dma_len0) == len);
		stable = jhash_3words(desc[idx].txd3, desc[idx].txd4, desc[idx].txd5 ^ desc[idx].txd6, stable);
	}

	/* Hardware's release cursor has advanced but does not yet own all
	 * descriptors. Limit by logical packet, not by descriptor count. */
	ring->thresh = 4;
	netif_tx_stop_all_queues(nd);
	mtk_w32(eth, qdma_address(ring, 1), Q_DRX);
	desc[6].txd3 |= TX_DMA_OWNER_CPU;
	desc[7].txd3 |= TX_DMA_OWNER_CPU;
	NEED(qdma_poll(eth, 0) == 0 && atomic_read(&ring->free_count) == 2);
	NEED(qdma_poll(eth, 1) == 1 && atomic_read(&ring->free_count) == 3);
	NEED(atomic_read(&qdma_freed) == 1 && mtk_r32(eth, Q_CRX) == qdma_address(ring, 6));
	NEED(qdma_poll(eth, 8) == 0 && atomic_read(&ring->free_count) == 4);
	NEED(atomic_read(&qdma_freed) == 1 && mtk_r32(eth, Q_CRX) == qdma_address(ring, 7));
	NEED(!ring->buf[7].data && ring->buf[0].data);
	partial = eth->tx_packets;

	desc[0].txd3 |= TX_DMA_OWNER_CPU;
	desc[1].txd3 |= TX_DMA_OWNER_CPU;
	NEED(qdma_poll(eth, 8) == 2 && atomic_read(&ring->free_count) == Q_SLOTS - 2);
	NEED(atomic_read(&qdma_freed) == 3 && !netif_queue_stopped(nd));
	NEED(mtk_r32(eth, Q_CRX) == qdma_address(ring, 1));
	NEED(!ring->buf[6].data && !ring->buf[7].data && !ring->buf[0].data && !ring->buf[1].data);
	NEED(eth->tx_packets == 3 && eth->tx_bytes == 3 * Q_HEAD + Q_FRAG);
	for (i = 0; i < 3; i++) {
#ifdef CONFIG_BQL
		const struct dql *dql = &netdev_get_tx_queue(nd, i)->dql;

		NEED(dql->num_queued == Q_HEAD + (i == 1 ? Q_FRAG : 0));
		NEED(dql->num_completed == dql->num_queued);
#endif
	}
	NEED(qdma_poll(eth, 8) == 0 && atomic_read(&qdma_freed) == 3);

#ifdef OWRT_RUST_FE
	/* Deliberate safety delta: C assumes coherent valid FD links.
	 * Exercise the Rust rejection only; do not run the invalid pointer
	 * through the C arm or include this case in the paired digest.
	 */
	desc[1].txd2 = qdma_address(ring, Q_SLOTS);
	mtk_w32(eth, qdma_address(ring, 2), Q_DRX);
	i = qdma_poll(eth, 8);
	desc[1].txd2 = qdma_address(ring, 2);
	mtk_w32(eth, qdma_address(ring, 1), Q_DRX);
	NEED(i == 0 && ring->last_free_ptr == qdma_address(ring, 1));
	NEED(atomic_read(&ring->free_count) == Q_SLOTS - 2);
#endif

	/* A full ring returns BUSY without transferring packet ownership;
	 * the resetting path instead consumes the same SKB without DMA. */
	skb = qdma_skb(0, false);
	NEED(skb);
	atomic_set(&ring->free_count, 1);
	NEED(qdma_transmit(ops, nd, &skb, false) == NETDEV_TX_BUSY && skb);
	NEED(atomic_read(&qdma_freed) == 3);
	set_bit(MTK_RESETTING, &eth->state);
	NEED(qdma_transmit(ops, nd, &skb, false) == NETDEV_TX_OK && !skb);
	NEED(atomic_read(&qdma_freed) == 4 && nd->stats.tx_dropped == 1);
	NEED(mtk_r32(eth, Q_CTX) == qdma_address(ring, 2));
	*digest = jhash_3words(partial, eth->tx_packets, eth->tx_bytes, stable);

	/* The existing busy/reset fixture deliberately altered free_count.
	 * Restore the empty ring and start a finite QDMA xmit_more burst
	 * with BQL credit. No last xmit_more=false call will arrive because
	 * the driver stops all queues at the low-water mark.
	 */
#ifdef OWRT_RUST_FE
	rust = true;
#else
	rust = false;
#endif
	clear_bit(MTK_RESETTING, &eth->state);
	ring->thresh = 1;
	atomic_set(&ring->free_count, Q_SLOTS - 2);
	netif_tx_start_all_queues(nd);
	qdma_refill_bql(nd);
	initial = qdma_address(ring, 2);
	head = qdma_address(ring, 7);
	for (i = 2; i < 7; i++) {
		skb = qdma_skb(i % 3, false);
		NEED(skb);
		NEED(qdma_transmit(ops, nd, &skb, true) == NETDEV_TX_OK);
		if (i < 6)
			NEED(mtk_r32(eth, Q_CTX) == initial && !netif_queue_stopped(nd));
	}
	NEED(netif_queue_stopped(nd) && atomic_read(&ring->free_count) == 1);
	NEED(ring->next_free == (void *)&desc[7]);
	observed = mtk_r32(eth, Q_CTX);
	NEED(observed == (rust ? head : initial));
	/* Only the descriptors reached by the observed doorbell can complete. */
	if (observed == head) {
		for (i = 2; i < 7; i++)
			desc[i].txd3 |= TX_DMA_OWNER_CPU;
		mtk_w32(eth, qdma_address(ring, 6), Q_DRX);
	}
	released = qdma_poll(eth, 8);
	NEED(released == (rust ? 5 : 0));
	NEED(atomic_read(&ring->free_count) == (rust ? Q_SLOTS - 2 : 1));
	pr_info("fe-qdma-liveness: stop-kick=%d completed=%u queued=5\n",
		observed == head, released);
	/* Supply the missing C doorbell to leave both rings equally empty
	 * before independently exercising the completion-budget issue.
	 */
	if (!rust) {
		mtk_w32(eth, head, Q_CTX);
		for (i = 2; i < 7; i++)
			desc[i].txd3 |= TX_DMA_OWNER_CPU;
		mtk_w32(eth, qdma_address(ring, 6), Q_DRX);
		NEED(qdma_poll(eth, 8) == 5);
	}
	NEED(atomic_read(&ring->free_count) == Q_SLOTS - 2);

	/* Three ordinary ndo_xdp_xmit frames have already completed when
	 * the single coalesced IRQ is serviced. A budget of 2 must signal
	 * exhaustion to NAPI despite BQL and SKB counters staying untouched.
	 * Poll directly, recording the pre-existing C return value separately.
	 */
	for (i = 0; i < 3; i++) {
		int sent;

		frame = qdma_xdp_frame();
		NEED(frame);
		local_bh_disable();
		sent = ops->ndo_xdp_xmit(nd, 1, &frame, XDP_XMIT_FLUSH);
		local_bh_enable();
		if (sent == 1)
			frame = NULL;
		NEED(sent == 1);
		desc[(i + 7) % Q_SLOTS].txd3 |= TX_DMA_OWNER_CPU;
	}
	NEED(mtk_r32(eth, Q_CTX) == qdma_address(ring, 2));
	mtk_w32(eth, qdma_address(ring, 1), Q_DRX);
	initial = eth->tx_packets;
	first = qdma_poll(eth, 2);
	NEED(first == (rust ? 2 : 0));
	NEED(eth->tx_packets == initial && ring->last_free_ptr == qdma_address(ring, 0));
	NEED(atomic_read(&ring->free_count) == Q_SLOTS - 3);
	leftover = qdma_poll(eth, 2);
	NEED(leftover == (rust ? 1 : 0) && eth->tx_packets == initial);
	NEED(ring->last_free_ptr == qdma_address(ring, 1));
	NEED(atomic_read(&ring->free_count) == Q_SLOTS - 2);
	pr_info("fe-qdma-liveness: xdp-budget=2 first-return=%d still-complete=1 next-return=%d\n",
		first, leftover);
	err = 0;
stop:
	if (frame)
		xdp_return_frame(frame);
	kfree_skb(skb);
	/* Synthetic DMA has no actual bus master, so teardown is quiescent
	 * even on a failed assertion before all simulated releases.
	 */
	if (ring->dma || ring->buf)
		fe_direct_free(eth);
	cancel_work_sync(&eth->tx_dim.work);
	cancel_work_sync(&eth->rx_dim.work);
out:
	if (nd)
		free_netdev(nd);
	vfree(mmio);
	kfree(eth);
	return err;
}

static int __init fe_qdma_init(void)
{
	struct device *dma;
	u32 digest = 0;
	int result;

	dma = root_device_register("fe-qdma-test");
	if (IS_ERR(dma))
		return PTR_ERR(dma);
	arch_setup_dma_ops(dma, true);
	result = dma_coerce_mask_and_coherent(dma, DMA_BIT_MASK(32));
	if (!result && dev_is_dma_coherent(dma))
		result = qdma_trial(dma, &digest);
	else if (!result)
		result = -EOPNOTSUPP;
	root_device_unregister(dma);
	pr_info("fe-qdma: result=%d digest=%08x\n", result, digest);
	return result;
}
late_initcall(fe_qdma_init);
