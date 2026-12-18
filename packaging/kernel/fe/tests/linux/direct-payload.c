// SPDX-License-Identifier: GPL-2.0-only
/* Guest Linux DMA API + skb/NAPI payload test, separate from direct.c.
 * Only DMA-coherent arm64 virt with RAM-backed registers and no NIC probe.
 * Descriptor completion is injected; this is not a hardware DMA emulator.
 */
#if !defined(FE_DIRECT_TEST) || defined(MODULE) || !defined(CONFIG_ARM64)
#error disposable arm64 guest builtin only
#endif
#include <linux/bitfield.h>
#include <linux/dma-mapping.h>
#include <linux/dma-map-ops.h>
#include <linux/filter.h>
#include <linux/init.h>
#include <linux/jhash.h>
#include <linux/platform_device.h>
#include <linux/vmalloc.h>
#include <net/sch_generic.h>
#include <net/page_pool/helpers.h>
#include "mtk_eth_soc.h"
#include "fe_direct.h"

#ifdef OWRT_RUST_FE
#include "fe_rs/fe.h"
int fe_direct_start_dma(struct mtk_eth *eth) { return mtk_start_dma(eth); }
#endif

#define DIRECT_PD_CTRL 0x2100
#define DIRECT_PD_RX 0x2110
#define DIRECT_PD_COUNT 0x2114
#define DIRECT_PD_CRX 0x2118
#define DIRECT_PD_RESET 0x211c
#define DIRECT_PAYLOAD_SIZE 48
#define DIRECT_TYPE 0x88b5

static const struct mtk_reg_map payload_regs = {
	.pdma = { .glo_cfg = DIRECT_PD_CTRL, .rx_ptr = DIRECT_PD_RX,
		  .rx_cnt_cfg = DIRECT_PD_COUNT, .pcrx_ptr = DIRECT_PD_CRX,
		  .rst_idx = DIRECT_PD_RESET },
};

static void payload_no_work(struct work_struct *work) { }

static int payload_napi(struct napi_struct *napi, int budget)
{
	/* Test exclusively invokes the private receive callback directly. */
	return 0;
}

static unsigned int payload_xdp_drop(const void *ctx, const struct bpf_insn *insn)
{
	return XDP_DROP;
}

static void payload_fill(void *buf, const struct net_device *dev, u32 len)
{
	struct ethhdr *hdr = buf;
	u8 *p = buf + ETH_HLEN;
	int i;

	ether_addr_copy(hdr->h_dest, dev->dev_addr);
	ether_addr_copy(hdr->h_source, (const u8[]){ 2, 0, 0, 0, 0, 7 });
	hdr->h_proto = htons(DIRECT_TYPE);
	for (i = 0; i < len - ETH_HLEN; ++i)
		p[i] = i ^ 0xa5;
}

static void payload_attach(struct mtk_eth *eth, struct mtk_mac *mac,
			   struct bpf_prog *prog)
{
#ifdef OWRT_RUST_FE
	rcu_assign_pointer(mac->fe_prog, prog);
#else
	rcu_assign_pointer(eth->prog, prog);
#endif
}

static void payload_rx_complete_port(struct mtk_eth *eth, u32 index, size_t len, u32 mac)
{
	struct mtk_rx_ring *ring = &eth->rx_ring[0];
	struct mtk_rx_dma *desc = ring->dma + index * sizeof(*desc);
	bool pool = !!ring->page_pool;
	size_t offset = pool ? MTK_PP_HEADROOM : NET_SKB_PAD + NET_IP_ALIGN;
	enum dma_data_direction direction = pool ?
		page_pool_get_dma_dir(ring->page_pool) : DMA_FROM_DEVICE;

	/* No real bus master exists: write the CPU allocation representing
	 * the coherent guest buffer, then return it and mark it complete.
	 */
	dma_sync_single_for_cpu(eth->dma_dev, desc->rxd1, len, direction);
	payload_fill(ring->data[index] + offset, eth->netdev[mac], len);
	dma_sync_single_for_device(eth->dma_dev, desc->rxd1, len, direction);
	desc->rxd4 = ((mac + 1) << 19) | RX_DMA_L4_VALID_V2 | MTK_RXD4_FOE_ENTRY;
	dma_wmb();
	WRITE_ONCE(desc->rxd2, RX_DMA_DONE | (len << 16));
}

static inline void payload_rx_complete(struct mtk_eth *eth, u32 index, size_t len)
{
	payload_rx_complete_port(eth, index, len, 0);
}

static int __init payload_trial(struct device *dma, unsigned int generation,
				u32 *digest)
{
	struct mtk_soc_data soc = {
		.reg_map = &payload_regs, .version = generation,
		.caps = generation == 1 ? MT7628_CAPS : 0,
		.tx = { .desc_shift = generation == 1 ? 4 : 5, .dma_size = 128,
			.dma_max_len = 2048 },
		.rx = { .desc_shift = 4, .dma_size = 16, .dma_max_len = 0x3fff,
			.dma_len_offset = 16, .dma_l4_valid = RX_DMA_L4_VALID_V2 },
	};
	const struct net_device_ops *ops = fe_direct_netdev_ops();
	struct mtk_eth *eth = kzalloc(sizeof(*eth), GFP_KERNEL);
	struct net_device *nd = alloc_etherdev(sizeof(struct mtk_mac));
	struct mtk_hw_stats *stats = kzalloc(sizeof(*stats), GFP_KERNEL);
	void *mmio = vzalloc(0x10000);
	struct mtk_mac *mac;
	struct mtk_rx_ring *rx;
	struct sk_buff *skb = NULL, *next;
	struct bpf_prog *prog = NULL;
	int err = -ENOMEM, n, k;
	bool sent = false;
	u32 digest_before = *digest;

#define NEED(expr) do { if (unlikely(!(expr))) { \
	pr_err("fe-payload: generation=%u fail line %d\n", generation, __LINE__); \
	err = -EINVAL; goto stop; } } while (0)
	if (!eth || !nd || !stats || !mmio)
		goto out;

	/* Unregistered netdev: supply the normal noop qdisc for BQL wake. */
	dev_init_scheduler(nd);
	eth->soc = &soc;
	eth->base = (void __iomem *)mmio;
	eth->dev = dma;
	eth->dma_dev = dma;
	eth->ip_align = NET_IP_ALIGN;
	eth->netdev[0] = nd;
	eth->dummy_dev = nd;
	spin_lock_init(&eth->page_lock);
	spin_lock_init(&stats->stats_lock);
	u64_stats_init(&stats->syncp);
	mac = netdev_priv(nd);
	eth->mac[0] = mac;
#ifdef OWRT_RUST_FE
	eth->fe_active = BIT(0);
#endif
	mac->hw = eth;
	mac->hw_stats = stats;
	eth_hw_addr_random(nd);
	nd->features &= ~NETIF_F_GRO;
	netif_napi_add(nd, &eth->rx_napi, payload_napi);
	INIT_WORK(&eth->rx_dim.work, payload_no_work);
	INIT_WORK(&eth->tx_dim.work, payload_no_work);
	eth->rx_dim.state = DIM_MEASURE_IN_PROGRESS;
	eth->tx_dim.state = DIM_MEASURE_IN_PROGRESS;
	rx = &eth->rx_ring[0];

	err = fe_direct_start_dma(eth);
	if (err) {
		pr_err("fe-payload: generation=%u start failed %d\n", generation, err);
		/* Both implementations unwind all partial state on this error. */
		goto napi;
	}
	NEED(!!rx->page_pool == (generation != 1));
	NEED(mtk_r32(eth, DIRECT_PD_COUNT) == 16);
	payload_rx_complete(eth, 0, ETH_HLEN + DIRECT_PAYLOAD_SIZE);
	local_bh_disable();
	n = fe_direct_rx(eth, 1);
	local_bh_enable();
	NEED(n == 1 && rx->calc_idx == 0 && eth->rx_packets == 1);
	NEED(eth->rx_bytes == ETH_HLEN + DIRECT_PAYLOAD_SIZE && !list_empty(&eth->rx_napi.rx_list));
	skb = list_first_entry(&eth->rx_napi.rx_list, struct sk_buff, list);
	list_del_init(&skb->list);
	eth->rx_napi.rx_count = 0;
	NEED(skb->len == DIRECT_PAYLOAD_SIZE && skb->protocol == htons(DIRECT_TYPE));
	NEED(skb->dev == nd && skb->ip_summed == CHECKSUM_UNNECESSARY);
	NEED(skb_rx_queue_recorded(skb) && skb_get_rx_queue(skb) == 0);
	*digest = jhash(skb->data, skb->len, *digest);
	kfree_skb(skb);
	skb = NULL;

	if (generation == 1) {
		/* Transmit the actual mapped linear SKB, then inject the fake
		 * PDMA consumer cursor and check actual completion/unmapping.
		 */
		skb = alloc_skb(128, GFP_KERNEL);
		NEED(skb);
		payload_fill(skb_put(skb, ETH_HLEN + DIRECT_PAYLOAD_SIZE), nd,
			     ETH_HLEN + DIRECT_PAYLOAD_SIZE);
		skb_reset_mac_header(skb);
		skb_set_queue_mapping(skb, 0);
		local_bh_disable();
		k = ops->ndo_start_xmit(skb, nd);
		local_bh_enable();
		sent = k == NETDEV_TX_OK;
		if (sent)
			skb = NULL; /* Linux contract: OK consumes it even on drop. */
		NEED(sent && eth->tx_ring.buf[0].data && !nd->stats.tx_dropped);
		NEED(mtk_r32(eth, MT7628_TX_CTX_IDX0) == 1);
		mtk_w32(eth, 1, MT7628_TX_DTX_IDX0);
		local_bh_disable();
		n = fe_direct_tx(eth, 1);
		local_bh_enable();
		NEED(n == 1 && eth->tx_ring.cpu_idx == 1 && !eth->tx_ring.buf[0].data);
		NEED(eth->tx_packets == 1 && eth->tx_bytes == ETH_HLEN + DIRECT_PAYLOAD_SIZE);
		*digest = jhash_1word(eth->tx_bytes, *digest);
	} else {
		/* Synthetic program dispatch runs through actual BPF/XDP core,
		 * bypassing loader/verification only; no real user program.
		 * Install on an engine with no actual bus master. XDP_DROP only
		 * reads skb metadata and does not use a TX DMA mapping.
		 */
		prog = bpf_prog_alloc(bpf_prog_size(1), GFP_KERNEL);
		NEED(prog);
		prog->bpf_func = payload_xdp_drop;
		payload_attach(eth, mac, prog);
		payload_rx_complete(eth, 1, ETH_HLEN + DIRECT_PAYLOAD_SIZE);
		local_bh_disable();
		n = fe_direct_rx(eth, 1);
		local_bh_enable();
		NEED(n == 1 && rx->calc_idx == 1 && eth->rx_packets == 2);
		NEED(stats->xdp_stats.rx_xdp_drop == 1 && list_empty(&eth->rx_napi.rx_list));
		NEED(eth->rx_bytes == ETH_HLEN + DIRECT_PAYLOAD_SIZE);
		*digest = jhash_1word(stats->xdp_stats.rx_xdp_drop, *digest);
	}
	err = 0;
stop:
	kfree_skb(skb);
	list_for_each_entry_safe(skb, next, &eth->rx_napi.rx_list, list) {
		list_del_init(&skb->list);
		kfree_skb(skb);
	}
	eth->rx_napi.rx_count = 0;
	if (prog) {
		payload_attach(eth, mac, NULL);
		synchronize_rcu();
		bpf_prog_free(prog);
	}
	/* This synthetic engine is physically just RAM and owns no DMA master. */
	mtk_w32(eth, 0, DIRECT_PD_CTRL);
	fe_direct_free(eth);
	if (eth->rx_ring[0].data || eth->tx_ring.buf)
		err = -EUCLEAN;
napi:
	cancel_work_sync(&eth->rx_dim.work);
	cancel_work_sync(&eth->tx_dim.work);
	netif_napi_del(&eth->rx_napi);
out:
	if (nd)
		free_netdev(nd);
	kfree(stats);
	vfree(mmio);
	kfree(eth);
	if (err)
		*digest = digest_before;
	return err;
}

#ifdef FE_SOFTBENCH
#include "fe_direct_bench.h"
#endif

#ifdef FE_DIRECT_XDP
#include "fe_direct_xdp.h"
#endif

static int __init fe_payload_init(void)
{
	struct device *dma;
	u32 digest = 0;
	int result1, result2, err, xdp_result = 0;

	dma = root_device_register("fe-payload-test");
	if (IS_ERR(dma))
		return PTR_ERR(dma);
	/* The in-RAM bus master is coherent by construction. */
	arch_setup_dma_ops(dma, true);
	err = dma_coerce_mask_and_coherent(dma, DMA_BIT_MASK(32));
	if (err || !dev_is_dma_coherent(dma)) {
		pr_err("fe-payload: skip: need coherent 32-bit virt DMA (%d)\n", err);
		root_device_unregister(dma);
		return -EOPNOTSUPP;
	}
	result1 = payload_trial(dma, 1, &digest);
	result2 = payload_trial(dma, 2, &digest);
	pr_info("fe-payload: streaming-txrx=%d pool-xdp=%d digest=%08x\n",
		result1, result2, digest);
#ifdef FE_SOFTBENCH
	if (!result1 && !result2 && fe_bench_enabled)
		fe_bench(dma);
#endif
#ifdef FE_DIRECT_XDP
	xdp_result = fe_xdp_direct(dma);
#endif
	root_device_unregister(dma);
	return result1 ? result1 : result2 ? result2 : xdp_result;
}
late_initcall(fe_payload_init);
