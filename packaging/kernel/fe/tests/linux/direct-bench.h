/* SPDX-License-Identifier: GPL-2.0-only */
/* Optional diagnostic; end-to-end software path, not physical throughput. */
#ifndef FE_SOFTBENCH
#error only use with the separately enabled virt software experiment
#endif
#include <asm/arch_timer.h>
#include <linux/of.h>

#define FE_BENCH_BATCH 4
#define FE_BENCH_WARM 128
#define FE_BENCH_BATCHES 1024
#define FE_BENCH_MMIO_SZ 0x10000

static bool __initdata fe_bench_enabled;
extern const struct of_device_id of_mtk_match[];

static int __init fe_bench_setup(char *arg)
{
	fe_bench_enabled = arg && !strcmp(arg, "1");
	return 1;
}
__setup("fe_softbench=", fe_bench_setup);

struct fe_bench_result {
	u64 rx, send, reclaim, empty;
	u64 rx_frames, tx_frames;
	u64 rx_bytes, tx_bytes;
	u32 digest;
	u32 min_rx, max_rx;
};

static inline u64 fe_bench_clock(void)
{
	/* Arm timer helper contains an ISB; compiler barrier orders all C
	 * instrumentation around the interval (not the hardware DMA path).
	 */
	barrier();
	return __arch_counter_get_cntvct();
}

static int fe_bench_rx_window(struct mtk_eth *eth, u32 length, bool measured,
			      struct fe_bench_result *result)
{
	struct mtk_rx_ring *r = &eth->rx_ring[0];
	struct sk_buff *skb, *next;
	unsigned long irq;
	u64 t0, t1;
	u32 i, seen = 0;
	int n, error = 0;

	for (i = 1; i <= FE_BENCH_BATCH; ++i)
		payload_rx_complete(eth, (r->calc_idx + i) % r->dma_size, length);

	local_bh_disable();
	local_irq_save(irq);
	t0 = fe_bench_clock();
	n = fe_direct_rx(eth, FE_BENCH_BATCH);
	t1 = fe_bench_clock();
	local_irq_restore(irq);
	local_bh_enable();

	list_for_each_entry_safe(skb, next, &eth->rx_napi.rx_list, list) {
		list_del_init(&skb->list);
		if (skb->len != length - ETH_HLEN || skb->protocol != htons(DIRECT_TYPE))
			error = -EBADMSG;
		result->digest = jhash(skb->data, skb->len, result->digest);
		++seen;
		kfree_skb(skb);
	}
	eth->rx_napi.rx_count = 0;
	if (error || n != FE_BENCH_BATCH || seen != FE_BENCH_BATCH)
		return -EIO;
	if (measured) {
		u32 ticks = t1 - t0;

		result->rx += ticks;
		result->rx_frames += seen;
		result->rx_bytes += (u64)seen * length;
		result->min_rx = min(result->min_rx, ticks);
		result->max_rx = max(result->max_rx, ticks);
	}
	return 0;
}

static int fe_bench_tx_window(struct mtk_eth *eth, u32 length, bool measured,
			      struct fe_bench_result *result)
{
	const struct net_device_ops *ops = fe_direct_netdev_ops();
	struct mtk_tx_ring *ring = &eth->tx_ring;
	struct net_device *dev = eth->netdev[0];
	struct sk_buff *pkts[FE_BENCH_BATCH] = {};
	unsigned long irq;
	u32 i, producer = ring->last_free_ptr, consumed = producer;
	u64 t0, t1, t2, t3;
	u64 byte_before = eth->tx_bytes;
	int n, error = -ENOMEM;
	u32 nsend = 0;

	for (i = 0; i < FE_BENCH_BATCH; ++i) {
		pkts[i] = alloc_skb(length + NET_SKB_PAD, GFP_KERNEL);
		if (!pkts[i])
			goto out;
		skb_reserve(pkts[i], NET_SKB_PAD);
		payload_fill(skb_put(pkts[i], length), dev, length);
		skb_reset_mac_header(pkts[i]);
		skb_set_queue_mapping(pkts[i], 0);
	}

	local_bh_disable();
	local_irq_save(irq);
	t0 = fe_bench_clock();
	for (i = 0; i < FE_BENCH_BATCH; ++i) {
		if (ops->ndo_start_xmit(pkts[i], dev) != NETDEV_TX_OK)
			break;
		++nsend;
	}
	t1 = fe_bench_clock();
	local_irq_restore(irq);
	local_bh_enable();

	for (i = 0; i < nsend; ++i) {
		struct mtk_tx_dma_v2 *node = ring->dma + (u32)(producer - ring->phys);
		u32 offset, idx;
		struct mtk_tx_dma_v2 *desc;

		/* Model QDMA's completion cursor: follow the hardware-linked
		 * descriptor chain from the previous release, then return OWN.
		 * Fake hardware writes are outside both timed intervals.
		 */
		producer = READ_ONCE(node->txd2);
		offset = (u32)(producer - ring->phys);
		idx = offset >> eth->soc->tx.desc_shift;
		if (idx >= ring->dma_size || ring->buf[idx].data != pkts[i])
			break;
		desc = ring->dma + offset;
		WRITE_ONCE(desc->txd3, READ_ONCE(desc->txd3) | TX_DMA_OWNER_CPU);
		consumed = producer;
	}
	if (i != FE_BENCH_BATCH) {
		error = -EIO;
		goto out;
	}
	dma_wmb();
	mtk_w32(eth, consumed, eth->soc->reg_map->qdma.drx_ptr);
	local_bh_disable();
	local_irq_save(irq);
	t2 = fe_bench_clock();
	n = fe_direct_tx(eth, FE_BENCH_BATCH);
	t3 = fe_bench_clock();
	local_irq_restore(irq);
	local_bh_enable();

	if (n != FE_BENCH_BATCH || eth->tx_bytes - byte_before != (u64)n * length) {
		error = -EIO;
		goto out;
	}
	if (measured) {
		result->send += t1 - t0;
		result->reclaim += t3 - t2;
		result->tx_frames += n;
		result->tx_bytes += (u64)n * length;
	}
	error = 0;
out:
	for (i = nsend; i < FE_BENCH_BATCH; ++i)
		kfree_skb(pkts[i]);
	return error;
}

static u64 fe_bench_empty_window(void)
{
	unsigned long irq;
	u64 begin, end;
	int i;

	local_bh_disable();
	local_irq_save(irq);
	begin = fe_bench_clock();
	for (i = 0; i < FE_BENCH_BATCH; ++i)
		barrier();
	end = fe_bench_clock();
	local_irq_restore(irq);
	local_bh_enable();
	return end - begin;
}

static void __init fe_bench(struct device *dma)
{
	const struct of_device_id *match;
	const struct mtk_soc_data *soc = NULL;
	struct mtk_eth *eth = kzalloc(sizeof(*eth), GFP_KERNEL);
	struct net_device *dev = alloc_etherdev_mqs(sizeof(struct mtk_mac),
						   MTK_QDMA_NUM_QUEUES, 1);
	struct mtk_hw_stats *stats = kzalloc(sizeof(*stats), GFP_KERNEL);
	void *mmio = vzalloc(FE_BENCH_MMIO_SZ);
	void *sram = NULL;
	dma_addr_t phys = 0;
	size_t size = 0;
	struct mtk_mac *mac;
	int err = -ENOMEM;
	bool started = false, napi_added = false;
	unsigned int i, j;
	const u32 lengths[] = {64, 1500};

	if (!eth || !dev || !stats || !mmio)
		goto out;
	for (match = of_mtk_match; match->compatible[0]; ++match) {
		if (!strcmp(match->compatible, "mediatek,mt7981-eth")) {
			soc = match->data;
			break;
		}
	}
	err = -EINVAL;
	if (!soc || !MTK_HAS_CAPS(soc->caps, MTK_QDMA) ||
	    !MTK_HAS_CAPS(soc->caps, MTK_SRAM) || soc->version != 2)
		goto out;

	dev_init_scheduler(dev);
	eth->soc = soc;
	/* ABI's SRAM partition offsets are fixed by the exact target data.
	 * Model that memory with a guest dma_alloc_coherent region. */
	size = ((size_t)soc->tx.fq_dma_size + 2 * MTK_QDMA_RING_SIZE)
		<< soc->tx.desc_shift;
	size += (size_t)soc->rx.dma_size << soc->rx.desc_shift;
	err = -ENOMEM;
	sram = dma_alloc_coherent(dma, size, &phys, GFP_KERNEL);
	if (!sram)
		goto out;
	eth->sram_base = sram;
	eth->phy_scratch_ring = phys;
	eth->base = (void __iomem *)mmio;
	eth->dev = dma;
	eth->dma_dev = dma;
	eth->ip_align = NET_IP_ALIGN;
	eth->netdev[0] = dev;
	eth->dummy_dev = dev;
	mac = netdev_priv(dev);
	mac->hw = eth;
	mac->hw_stats = stats;
	eth->mac[0] = mac;
#ifdef OWRT_RUST_FE
	eth->fe_active = BIT(0);
#endif
	spin_lock_init(&eth->page_lock);
	spin_lock_init(&stats->stats_lock);
	u64_stats_init(&stats->syncp);
	eth_hw_addr_random(dev);
	dev->features &= ~NETIF_F_GRO;
	netif_napi_add(dev, &eth->rx_napi, payload_napi);
	napi_added = true;
	INIT_WORK(&eth->rx_dim.work, payload_no_work);
	INIT_WORK(&eth->tx_dim.work, payload_no_work);
	eth->rx_dim.state = DIM_MEASURE_IN_PROGRESS;
	eth->tx_dim.state = DIM_MEASURE_IN_PROGRESS;

	err = fe_direct_start_dma(eth);
	if (err)
		goto out;
	started = true;
	for (i = 0; i < ARRAY_SIZE(lengths); ++i) {
		struct fe_bench_result result = { .min_rx = U32_MAX };

		for (j = 0; j < FE_BENCH_WARM + FE_BENCH_BATCHES; ++j) {
			bool measured = j >= FE_BENCH_WARM;

			err = fe_bench_rx_window(eth, lengths[i], measured, &result);
			if (err)
				goto out;
			err = fe_bench_tx_window(eth, lengths[i], measured, &result);
			if (err)
				goto out;
			if (measured)
				result.empty += fe_bench_empty_window();
			cond_resched();
		}
		pr_info("fe-softbench: bytes_per_frame=%u tick_hz=%u warm_batches=%u batches=%u frames_per_batch=%u rx_ticks=%llu tx_submit_ticks=%llu tx_reclaim_ticks=%llu empty_ticks=%llu rx_batch_min_ticks=%u rx_batch_max_ticks=%u rx_frames=%llu tx_frames=%llu rx_bytes=%llu tx_bytes=%llu digest=%08x\n",
			lengths[i], arch_timer_get_cntfrq(), FE_BENCH_WARM, FE_BENCH_BATCHES,
			FE_BENCH_BATCH, result.rx, result.send, result.reclaim, result.empty,
			result.min_rx, result.max_rx, result.rx_frames, result.tx_frames,
			result.rx_bytes, result.tx_bytes, result.digest);
	}
out:
	if (started) {
		mtk_w32(eth, 0, soc->reg_map->qdma.glo_cfg);
		mtk_w32(eth, 0, soc->reg_map->pdma.glo_cfg);
#ifndef OWRT_RUST_FE
		/* Stock frees QDMA scratch backing without releasing its
		 * streaming mapping; balance the successful startup here.
		 * No additional unmap on the Rust side.
		 */
		for (i = 0; i < soc->tx.fq_dma_size; i += MTK_FQ_DMA_LENGTH) {
			struct mtk_tx_dma_v2 *d = sram + ((size_t)i << soc->tx.desc_shift);
			size_t len = min_t(u32, soc->tx.fq_dma_size - i, MTK_FQ_DMA_LENGTH) *
				     MTK_QDMA_PAGE_SIZE;

			dma_unmap_single(dma, d->txd1, len, DMA_FROM_DEVICE);
		}
#endif
		fe_direct_free(eth);
	}
	if (napi_added) {
		cancel_work_sync(&eth->rx_dim.work);
		cancel_work_sync(&eth->tx_dim.work);
		netif_napi_del(&eth->rx_napi);
	}
	if (sram)
		dma_free_coherent(dma, size, sram, phys);
	if (dev)
		free_netdev(dev);
	kfree(stats);
	vfree(mmio);
	kfree(eth);
	pr_info("fe-softbench: status=%d\n", err);
}
