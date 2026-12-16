// SPDX-License-Identifier: GPL-2.0-only
/* Test-only arm64 virt late initcall: RAM-backed FE registers, no NIC probe,
 * no packets transmitted, no external traffic, no real device accesses.
 */
#if !defined(FE_DIRECT_TEST) || defined(MODULE)
#error this test is built-in on disposable virt test kernels only
#endif
#include <linux/bitfield.h>
#include <linux/crc32.h>
#include <linux/dma-mapping.h>
#include <linux/init.h>
#include <linux/jhash.h>
#include <linux/platform_device.h>
#include <linux/vmalloc.h>
#include "mtk_eth_soc.h"
#include "fe_direct.h"

#ifdef OWRT_RUST_FE
#include "fe_rs/fe.h"
const struct net_device_ops *fe_direct_netdev_ops(void) { return &mtk_netdev_ops; }
const struct ethtool_ops *fe_direct_ethtool_ops(void) { return &mtk_ethtool_ops; }
int fe_direct_rx(struct mtk_eth *eth, int budget)
{
	return mtk_poll_rx(&eth->rx_napi, budget, eth);
}
int fe_direct_tx(struct mtk_eth *eth, int budget) { return mtk_poll_tx(eth, budget); }
void fe_direct_free(struct mtk_eth *eth) { mtk_dma_free(eth); }
#endif

/* Non-destructive RAM slots for CPU index writes. */
#define RX_INDEX0 0x2100
#define RX_INDEX1 0x2104
#define TEST_RING_SIZE 4

static const struct mtk_reg_map regs;
static const struct mtk_soc_data pdma_soc = {
	.reg_map = &regs, .version = 1, .caps = MT7628_CAPS,
	.tx = { .desc_shift = 4, .dma_size = TEST_RING_SIZE, .dma_max_len = 2048 },
	.rx = { .desc_shift = 4, .dma_size = TEST_RING_SIZE, .dma_max_len = 0x3fff,
		.dma_len_offset = 16 },
};

static void fe_direct_no_work(struct work_struct *work) { }

static int __init fe_direct_init(void)
{
	const struct net_device_ops *ops = fe_direct_netdev_ops();
	const struct ethtool_ops *et = fe_direct_ethtool_ops();
	struct mtk_eth *eth;
	struct mtk_mac *mac;
	struct net_device *dev = NULL;
	struct sk_buff *skb = NULL;
	struct mtk_rx_dma *rxd;
	struct mtk_rx_ring *r0, *r1;
	struct rtnl_link_stats64 stats = {};
	struct mtk_hw_stats *hs;
	u8 *strings = NULL;
	void *mmio = NULL;
	u32 digest = 0;
	unsigned int passed = 0, failed = 0;
	unsigned int i;
	int n, k;
	bool tx_owned;
	u64 skb_freed = 0;

#define CHECK(v) do { if (v) ++passed; else { ++failed; \
	pr_err("fe-direct: failed line %d\n", __LINE__); } } while (0)
	eth = kzalloc(sizeof(*eth), GFP_KERNEL);
	mmio = vzalloc(0x10000);
	dev = alloc_etherdev_mqs(sizeof(*mac), 4, 1);
	hs = kzalloc(sizeof(*hs), GFP_KERNEL);
	if (!eth || !mmio || !dev || !hs) {
		++failed;
		goto out;
	}
	eth->base = (void __iomem *)mmio;
	eth->soc = &pdma_soc;
	eth->netdev[0] = dev;
	mac = netdev_priv(dev);
	eth->mac[0] = mac;
#ifdef OWRT_RUST_FE
	eth->fe_active = BIT(0);
#endif
	mac->hw = eth;
	mac->hw_stats = hs;
	spin_lock_init(&eth->page_lock);
	spin_lock_init(&hs->stats_lock);
	u64_stats_init(&hs->syncp);
	INIT_WORK(&eth->rx_dim.work, fe_direct_no_work);
	INIT_WORK(&eth->tx_dim.work, fe_direct_no_work);
	eth->rx_dim.state = DIM_MEASURE_IN_PROGRESS;
	eth->tx_dim.state = DIM_MEASURE_IN_PROGRESS;

	skb = alloc_skb(128, GFP_KERNEL);
	if (!skb) {
		++failed;
		goto out;
	}
	skb_reset_mac_header(skb);
	eth_hdr(skb)->h_proto = htons(ETH_P_IP);
	for (i = 0; i < 8; ++i) {
		mac->id = i;
		k = ops->ndo_select_queue(dev, skb, NULL);
		CHECK(k == (i < 4 ? i : 0));
		digest = jhash_1word(k, digest);
	}
	mac->id = 0;

	/* BUSY does not consume skb; resetting does. Neither reaches DMA. */
	eth->tx_ring.dma_size = TEST_RING_SIZE;
	atomic_set(&eth->tx_ring.free_count, 1);
	k = ops->ndo_start_xmit(skb, dev);
	tx_owned = k == NETDEV_TX_BUSY;
	CHECK(tx_owned);
	CHECK(netif_queue_stopped(dev));
	if (!tx_owned)
		skb = NULL;
	if (skb) {
		set_bit(MTK_RESETTING, &eth->state);
		k = ops->ndo_start_xmit(skb, dev);
		CHECK(k == NETDEV_TX_OK);
		if (k == NETDEV_TX_OK)
			skb = NULL;
		skb_freed = dev->stats.tx_dropped;
		CHECK(skb_freed == 1);
	}

	/* Run both RX versions on actual descriptor arrays. Resetting forces
	 * rearm without creating SKBs or accessing a real DMA domain.
	 */
	r0 = &eth->rx_ring[0];
	r1 = &eth->rx_ring[1];
	for (i = 0; i < MTK_MAX_RX_RING_NUM; ++i) {
		struct mtk_rx_ring *ring = &eth->rx_ring[i];
		ring->dma = kcalloc(TEST_RING_SIZE, sizeof(*rxd), GFP_KERNEL);
		ring->data = kcalloc(TEST_RING_SIZE, sizeof(*ring->data), GFP_KERNEL);
		ring->dma_size = TEST_RING_SIZE;
		ring->calc_idx = TEST_RING_SIZE - 1;
		ring->buf_size = 2048;
		ring->crx_idx_reg = RX_INDEX0 + 4 * i;
		if (!ring->dma || !ring->data) {
			++failed;
			goto rings;
		}
	}
	eth->hwlro = true;
	rxd = r0->dma;
	rxd[0].rxd1 = 0x561234;
	rxd[0].rxd2 = RX_DMA_DONE;
	rxd[1].rxd2 = RX_DMA_DONE;
	rxd = r1->dma;
	rxd[0].rxd2 = RX_DMA_DONE;
	CHECK(fe_direct_rx(eth, 0) == 0);
	CHECK(mtk_r32(eth, RX_INDEX0) == 0 && eth->rx_packets == 0);
	CHECK(fe_direct_rx(eth, 2) == 2);
	CHECK(r0->calc_idx == 1 && r1->calc_idx == TEST_RING_SIZE - 1);
	CHECK(mtk_r32(eth, RX_INDEX0) == 1);
	rxd = r0->dma;
	CHECK(rxd[0].rxd1 == 0x561234);
	CHECK(rxd[0].rxd2 == RX_DMA_LSO && rxd[1].rxd2 == RX_DMA_LSO);
	CHECK(fe_direct_rx(eth, 8) == 1);
	CHECK(fe_direct_rx(eth, 8) == 0);
	CHECK(r1->calc_idx == 0 && mtk_r32(eth, RX_INDEX1) == 0);
	CHECK(eth->rx_packets == 3 && eth->rx_bytes == 0);
	digest = jhash_2words(eth->rx_packets, eth->rx_bytes, digest);
	eth->hwlro = false;
	clear_bit(MTK_RESETTING, &eth->state);

	/* Stock PDMA completion walks a DMA_DUMMY descriptor without
	 * decrementing its packet budget. The next empty slot is a stop.
	 */
	eth->tx_ring.dma = kcalloc(TEST_RING_SIZE, sizeof(struct mtk_tx_dma), GFP_KERNEL);
	eth->tx_ring.buf = kcalloc(TEST_RING_SIZE, sizeof(struct mtk_tx_buf), GFP_KERNEL);
	if (eth->tx_ring.dma && eth->tx_ring.buf) {
		eth->tx_ring.dma_size = TEST_RING_SIZE;
		eth->tx_ring.buf[0].data = (void *)MTK_DMA_DUMMY_DESC;
		eth->tx_ring.thresh = 4;
		atomic_set(&eth->tx_ring.free_count, 1);
		mtk_w32(eth, 2, MT7628_TX_DTX_IDX0);
		CHECK(fe_direct_tx(eth, 0) == 0 && eth->tx_ring.cpu_idx == 0);
		CHECK(fe_direct_tx(eth, 2) == 0 && eth->tx_ring.cpu_idx == 1);
		CHECK(atomic_read(&eth->tx_ring.free_count) == 2);
		CHECK(!eth->tx_ring.buf[0].data && eth->tx_packets == 0);
		digest = jhash_1word(eth->tx_ring.cpu_idx, digest);
	} else {
		++failed;
	}

	et->set_msglevel(dev, 0xa5a50001);
	CHECK(et->get_msglevel(dev) == 0xa5a50001);
	CHECK(et->get_sset_count(dev, ETH_SS_TEST) == -EOPNOTSUPP);
	n = et->get_sset_count(dev, ETH_SS_STATS);
	CHECK(n > 0 && n < 128);
	if (n > 0 && n < 128) {
		strings = kmalloc_array(n, ETH_GSTRING_LEN, GFP_KERNEL);
		if (strings) {
			memset(strings, 0x55, n * ETH_GSTRING_LEN);
			et->get_strings(dev, ETH_SS_STATS, strings);
			CHECK(strings[0] != 0 && strings[0] != 0x55);
			digest = jhash(strings, n * ETH_GSTRING_LEN, digest);
		} else {
			++failed;
		}
	}

	/* Empty teardown resets BQL and the software pointers. Before calling
	 * dma_free leave no fake DMA allocations installed in the eth object.
	 */
	kfree(eth->tx_ring.dma);
	kfree(eth->tx_ring.buf);
	memset(&eth->tx_ring, 0, sizeof(eth->tx_ring));
	ops->ndo_get_stats64(dev, &stats);
	digest = jhash_1word((u32)skb_freed, digest);
rings:
	for (i = 0; i < MTK_MAX_RX_RING_NUM; ++i) {
		kfree(eth->rx_ring[i].data);
		kfree(eth->rx_ring[i].dma);
		memset(&eth->rx_ring[i], 0, sizeof(eth->rx_ring[i]));
	}
	eth->hwlro = false;
	fe_direct_free(eth);
	CHECK(!eth->tx_ring.buf && !eth->rx_ring[0].data);
	cancel_work_sync(&eth->rx_dim.work);
	cancel_work_sync(&eth->tx_dim.work);
out:
	kfree_skb(skb);
	if (dev)
		free_netdev(dev);
	kfree(hs);
	kfree(strings);
	vfree(mmio);
	kfree(eth);
	pr_info("fe-direct: pass=%u fail=%u digest=%08x\n", passed, failed, digest);
	return failed ? -EINVAL : 0;
}
late_initcall(fe_direct_init);
