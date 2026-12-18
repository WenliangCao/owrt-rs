// SPDX-License-Identifier: GPL-2.0-only
/* Real Linux IDR + extracted mt76 RX functions. Fake page pool and DMA. */
#include <assert.h>
#include <linux/align.h>
#include <linux/bitmap.h>
#include <linux/idr.h>
#include <linux/slab.h>
#include <linux/kernel.h>
#include <linux/errno.h>
#include <linux/list.h>
#include <linux/bitfield.h>
#include "test.h"

#define CONFIG_NET_MEDIATEK_SOC_WED 1
#define CONFIG_ARCH_DMA_ADDR_T_64BIT 1
#define SKB_WITH_OVERHEAD(s) ((s) - 320)
#define L1_CACHE_ALIGN(s) ALIGN(s, 64)
#define offset_in_page(p) ((unsigned long)(p) & 4095)
#define __iomem
#define local_bh_disable() ((void)0)
#define local_bh_enable() ((void)0)
#ifndef WARN_ON_ONCE
#define WARN_ON_ONCE(x) (x)
#endif

typedef u64 dma_addr_t;
#include "fixture.h"

extern struct kmem_cache *radix_tree_node_cachep;
extern void kmem_cache_set_non_kernel(struct kmem_cache *, unsigned int);
extern unsigned long kmem_cache_nr_allocated(struct kmem_cache *);
static unsigned int rxwis, peak, allocated, released, limit;
static dma_addr_t synced;
static unsigned char arena[16384][MT_RX_BUF_SIZE] __aligned(4096);
static bool in_use[ARRAY_SIZE(arena)];

static void *new_rxwi(size_t size)
{
	assert(size == 64);
	if (++rxwis > peak)
		peak = rxwis;
	return calloc(1, size);
}
#define kzalloc(s, flags) new_rxwi(s)
#define kfree(t) do { assert(rxwis); rxwis--; free(t); } while (0)

static void *mt76_get_page_pool_buf(struct mt76_queue *q, void *offset, u32 size)
{
	assert(size == MT_RX_BUF_SIZE);
	if (allocated == limit)
		return NULL;
	assert(allocated < ARRAY_SIZE(arena) && !in_use[allocated]);
	in_use[allocated] = true;
	*(u32 *)offset = (allocated & 1) * MT_RX_BUF_SIZE;
	return arena[allocated++];
}

static unsigned int fragment(void *p)
{
	size_t index = ((unsigned long)p - (unsigned long)arena) / MT_RX_BUF_SIZE;

	assert(index < allocated && p == arena[index] && in_use[index]);
	return index;
}

static void mt76_put_page_pool_buf(void *p, bool direct)
{
	in_use[fragment(p)] = false;
	released++;
}

#define virt_to_head_page(p) (fragment(p) / 2)
/* Deliberately non-identity mapping with nonzero high DMA address bits. */
#define page_pool_get_dma_addr(page) (0xa10000000ULL + (page) * 8192)
#define page_pool_get_dma_dir(pool) 2
static void dma_sync_single_for_cpu(void *dev, dma_addr_t addr, u32 size, int dir)
{
	assert(dir == 2 && size == 1728 && !synced);
	synced = addr;
}

#define MT_RXQ_RING_BASE(q) 0
#define MT_RXQ_ID(q) (q)
#define MT_WED_RX_RING_BASE 0
#define dmam_alloc_coherent(dev, size, dma, flags) calloc(1, size)
#define dma_alloc_coherent(dev, size, dma, flags) calloc(1, size)
#define devm_kzalloc(dev, size, flags) calloc(1, size)
#define mt76_create_page_pool(dev, q) 0
#define mt76_queue_alloc(dev, q, idx, n, s, base) \
	mt76_dma_alloc_queue(&(dev)->mt76, q, idx, n, s, base)
#define dev_warn(...) ((void)0)
#define U16_MAX 65535
#define MTK_WED_AX3000T_RX_RING_SIZE 512
#define MTK_WED_AX3000T_RX_NPKT 4096
static bool accepted;
#define mtk_wed_ax3000t_profile(r, n) (accepted && (r) == 512 && (n) == 4096)
/* Simulate delayed visibility of a new descriptor. Linux's DMA barrier is
 * the point at which the new token and status become visible to these loads.
 * This exercises control flow, not a model of the ARM memory system.
 */
static struct mt76_desc *pending;
static void publish(void)
{
	assert(pending);
	pending->info = cpu_to_le32(0x1234);
	pending->buf1 = cpu_to_le32(FIELD_PREP(MT_DMA_CTL_TOKEN, 14));
	pending = NULL;
}
#undef dma_rmb
#define dma_rmb() publish()
#include "rx.h"

static void free_queues(struct mt76_dev *m)
{
	for (int i = 0; i < __MT_RXQ_MAX; i++) {
		struct mt76_queue *q = &m->q_rx[i];

		if (!q->ndesc)
			continue;
		free(q->desc);
		free(q->entry);
		pthread_mutex_destroy(&q->lock);
		pthread_mutex_destroy(&q->cleanup_lock);
	}
}

static u8 fake_regs[128];

static void check_queues(void)
{
	for (int flags = 0; flags < 128; ++flags) {
		struct mt7915_dev d = {};
		struct mt76_dev *m = &d.mt76;
		struct mtk_wed_device *w = &m->mmio.wed;
		typeof(*d.phy.mt76) phy = { .band_idx = !!(flags & 1) };
		bool pci = flags & 4, ax = flags & 8;
		int count, ring, negotiated;

		d.phy.mt76 = &phy;
		m->mmio.regs = fake_regs;
		d.dbdc_support = flags & 2;
		m->rev = (ax ? 0x7981u : 0x7906u) << 16;
		w->version = flags & 16 ? 2 : 1;
		accepted = flags & 32;
		negotiated = negotiate(&d, pci);
		assert(negotiated == !(WED_CLEANUP && ax && !pci && !accepted));
		w->active = negotiated && (flags & 64);
		assert(w->wlan.rx_nbuf == 65536);
		bool compact = WED_CLEANUP && !pci && ax && accepted;
		assert(w->wlan.rx_npkt == (compact ? 4096 : 12288));
		m->rx_token_size = w->wlan.rx_npkt;
		assert(!allocate(&d));
		bool wed_rx = w->active && w->version == 2;
		ring = wed_rx && compact ? 512 : 1536;
		count = !phy.band_idx + !!(d.dbdc_support || phy.band_idx);
		assert(m->rx_token_size == w->wlan.rx_npkt + (wed_rx ? count * ring : 0));
		assert(m->q_rx[MT_RXQ_MAIN].ndesc == (phy.band_idx ? 0 : ring));
		assert(m->q_rx[MT_RXQ_BAND1].ndesc ==
		       (d.dbdc_support || phy.band_idx ? ring : 0));
		assert(m->q_rx[MT_RXQ_MCU_WA].ndesc == 512);
		assert(m->q_rx[MT_RXQ_MAIN_WA].ndesc == 512);
		for (int i = 0; i < __MT_RXQ_MAX; i++) {
			struct mt76_queue *q = &m->q_rx[i];
			bool data = i == MT_RXQ_MAIN || i == MT_RXQ_BAND1;

			if (q->ndesc)
				assert(!q->entry == (DIRECT_RX && data && compact && wed_rx));
		}
		free_queues(m);
	}
}

static struct mt76_dev d;
static struct mtk_wed_bm_desc bm[65536];
static const int qid[] = { MT_RXQ_MAIN, MT_RXQ_BAND1 };

static struct mtk_wed_device *begin(int ring, int npkt)
{
	struct mtk_wed_device *w = &d.mmio.wed;

	memset(&d, 0, sizeof(d));
	memset(bm, 0, sizeof(bm));
	idr_init(&d.rx_token);
	spin_lock_init(&d.rx_token_lock);
	spin_lock_init(&d.wed_lock);
	INIT_LIST_HEAD(&d.rxwi_cache);
	kmem_cache_set_non_kernel(radix_tree_node_cachep, 65536);
	d.rev = 0x79810000;
	d.mmio.regs = fake_regs;
	d.rx_token_size = npkt + 2 * ring;
	w->active = true;
	w->version = 2;
	w->wlan.ax_rx_ring_size = ring;
	w->rx_buf_ring.desc = bm;
	for (int i = 0; i < 2; i++) {
		struct mt76_queue *q = &d.q_rx[qid[i]];

		q->flags = MT_WED_Q_RX(i);
		q->wed = w;
		assert(!mt76_dma_alloc_queue(&d, q, i, ring, MT_RX_BUF_SIZE, 0));
		assert(!q->entry == DIRECT_RX);
	}
	limit = ARRAY_SIZE(arena);
	peak = allocated = released = 0;
	return w;
}

static void end(void)
{
	/* Detached state cannot be used to guess the type of a live ID. */
	d.mmio.wed.wlan.ax_rx_ring_size = 0;
	d.mmio.wed.version = 0;
	mt76_wed_release_rx_buf(&d.mmio.wed);
	mt76_wed_release_rx_buf(&d.mmio.wed);
	assert(idr_is_empty(&d.rx_token));
	assert(list_empty(&d.rxwi_cache));
	assert(!rxwis && allocated == released);
	idr_destroy(&d.rx_token);
	free_queues(&d);
	pthread_mutex_destroy(&d.rx_token_lock);
	pthread_mutex_destroy(&d.wed_lock);
}

static void completion_order(void)
{
	struct mtk_wed_device *w = begin(16, 130);
	struct mt76_queue *q = &d.q_rx[MT_RXQ_MAIN];
	struct mt76_desc *desc = q->desc;
	bool more, drop;
	u32 info;
	int len;
	void *ptr;

	assert(mt76_dma_rx_fill_buf(&d, q, false) == 15);
	pending = desc;
	assert(!mt76_dma_dequeue(&d, q, false, &len, &info, &more, &drop));
	assert(pending && !q->tail && q->queued == 15);
	desc->ctrl = cpu_to_le32(MT_DMA_CTL_DMA_DONE | MT_DMA_CTL_LAST_SEC0 |
				 FIELD_PREP(MT_DMA_CTL_SD_LEN0, 64));
	ptr = mt76_dma_dequeue(&d, q, false, &len, &info, &more, &drop);
	assert(!more && !drop && len == 64 && q->tail == 1 && q->queued == 14);
	if (WED_CLEANUP) {
		assert(!pending && ptr == arena[14] && info == 0x1234);
		assert(idr_find(&d.rx_token, 0) && !idr_find(&d.rx_token, 14));
	} else {
		assert(pending && ptr == arena[0] && info == 0);
		assert(!idr_find(&d.rx_token, 0) && idr_find(&d.rx_token, 14));
		pending = NULL;
	}
	mt76_put_page_pool_buf(ptr, false);
	synced = 0;
	/* A stopped flush must not wait for device completion. */
	ptr = mt76_dma_dequeue(&d, q, true, NULL, NULL, &more, NULL);
	assert(ptr == arena[1]);
	mt76_put_page_pool_buf(ptr, false);
	synced = 0;
	end();

	/* TX-free on v3 requires both status bits. v2 never sets M_DONE. */
	for (int version = 2; version <= 3; ++version) {
		w = begin(16, 130);
		w->version = version;
		q = &d.q_rx[MT_RXQ_MAIN_WA];
		q->flags = MT_WED_Q_TXFREE;
		q->wed = w;
		assert(!mt76_dma_alloc_queue(&d, q, 2, 16, MT_RX_BUF_SIZE, 0));
		assert(mt76_dma_rx_fill_buf(&d, q, false) == 15);
		desc = q->desc;
		pending = desc;
		desc->ctrl = cpu_to_le32(MT_DMA_CTL_DMA_DONE | MT_DMA_CTL_LAST_SEC0 |
					 FIELD_PREP(MT_DMA_CTL_SD_LEN0, 64));
		if (version == 3) {
			assert(!mt76_dma_dequeue(&d, q, false, &len, &info, &more, &drop));
			assert(pending && !q->tail && q->queued == 15);
			desc->ctrl |= cpu_to_le32(MT_DMA_CTL_M_DONE);
		}
		ptr = mt76_dma_dequeue(&d, q, false, &len, &info, &more, &drop);
		assert(ptr == arena[0] && !more && !drop && len == 64);
		assert(!pending == WED_CLEANUP && info == (WED_CLEANUP ? 0x1234 : 0));
		pending = NULL;
		mt76_put_page_pool_buf(ptr, false);
		synced = 0;
		for (int i = 1; i < 15; i++)
			mt76_put_page_pool_buf(q->entry[i].buf, false);
		end();
	}
}

static void profile(int ring, int npkt)
{
	struct mtk_wed_device *w = begin(ring, npkt);
	int n = d.rx_token_size - 2;
	unsigned int nodes = 0;

	/* Do not charge delayed RCU frees from the previous size. */
	rcu_barrier();
	assert(!kmem_cache_nr_allocated(radix_tree_node_cachep));
	for (int i = 0; i < 2; i++)
		assert(mt76_dma_rx_fill_buf(&d, &d.q_rx[qid[i]], false) == ring - 1);
	assert(!mt76_wed_init_rx_buf(w, npkt));
	assert(peak == (DIRECT_RX ? 0 : n));
	for (int count = n; count > 1; ) {
		count = (count + 63) / 64;
		nodes += count;
	}
	assert(nodes == kmem_cache_nr_allocated(radix_tree_node_cachep));
	fprintf(stderr, "cleanup=%d direct=%d R=%d N=%d fragments=%d IDR_nodes=%u RXWI=%u bytes\n",
		WED_CLEANUP, DIRECT_RX, ring, npkt, n, nodes, peak * 64);
	assert(fwrite(bm, sizeof(*bm), npkt, stdout) == npkt);
	for (int i = 0; i < 2; i++)
		assert(fwrite(d.q_rx[qid[i]].desc, sizeof(struct mt76_desc), ring, stdout) == ring);
	/* Out-of-order completions may name a BM buffer or the other queue. */
	for (int i = 0; i < n; i++) {
		struct mt76_queue *q = &d.q_rx[qid[i & 1]];
		int idx = i % ring, token = (n / 3 + n - i) % n;
		bool more, drop;
		u32 info;
		int len;

		q->desc[idx].buf1 = FIELD_PREP(MT_DMA_CTL_TOKEN, token) |
			(i % 7 == 0 ? MT_DMA_CTL_WO_DROP : 0);
		q->desc[idx].ctrl = FIELD_PREP(MT_DMA_CTL_SD_LEN0, i % 1728) |
			(i % 3 ? MT_DMA_CTL_LAST_SEC0 : 0);
		q->desc[idx].info = i;
		void *ptr = mt76_dma_get_buf(&d, q, idx, &len, &info, &more, &drop, false);
		assert(ptr == arena[token]);
		assert(synced == page_pool_get_dma_addr(token / 2) + (token & 1) * 2048);
		assert(more == !(i % 3) && drop == !(i % 7));
		assert(len == i % 1728 && info == i);
		synced = 0;
		assert(!mt76_dma_get_buf(&d, q, idx, NULL, NULL, &more, NULL, true));
		assert(!synced);
		mt76_put_page_pool_buf(ptr, false);
	}
	assert(released == n);
	end();
}

/* Independent data queues may legitimately be using distinct layouts. */
static void mixed(void)
{
	for (int mode = 0; mode < 6; mode++) {
		struct mtk_wed_device *w = begin(16, 130);
		struct mt76_queue *q = &d.q_rx[MT_RXQ_BAND1];

		assert(!mt76_wed_init_rx_buf(w, 130));
		assert(peak == (DIRECT_RX ? 0 : 130));
		switch (mode) {
		case 0: q->buf_offset = 64; break;
		case 1:
			q = &d.q_rx[MT_RXQ_RRO_BAND1];
			q->flags = MT_WED_RRO_Q_DATA(1);
			q->wed = w;
			assert(!mt76_dma_alloc_queue(&d, q, 1, 16, MT_RX_BUF_SIZE, 0));
			assert(q->entry);
			break;
		case 2: w->version = 3; break;
		case 3: w->wlan.ax_rx_ring_size = 0; break;
		case 4: w->wlan.hw_rro = true; break;
		case 5: d.rev = 0x79860000; break;
		}
		assert(mt76_dma_rx_fill_buf(&d, q, false) == 15);
		assert(peak == (DIRECT_RX ? 15 : 145));
		if (mode == 1) {
			struct mt76_txwi_cache *t = mt76_rx_token_release(&d, 130);

			assert(t && t->qid == MT_RXQ_RRO_BAND1 && t->ptr == arena[130]);
			mt76_put_page_pool_buf(t->ptr, false);
			t->ptr = NULL;
			mt76_put_rxwi(&d, t);
		} else {
			void *p = mt76_dma_get_buf(&d, q, 0, NULL, NULL, NULL, NULL, true);

			assert(p == arena[130]);
			assert(synced == page_pool_get_dma_addr(65) + q->buf_offset);
			synced = 0;
			mt76_put_page_pool_buf(p, false);
			/* The next fill reuses ID 130, now possibly with a new type. */
			q->queued--;
			q->buf_offset = 0;
			w->version = 2;
			w->wlan.ax_rx_ring_size = 16;
			w->wlan.hw_rro = false;
			d.rev = 0x79810000;
			assert(mt76_dma_rx_fill_buf(&d, q, false) == 1);
			assert(FIELD_GET(MT_DMA_CTL_TOKEN, q->desc[15].buf1) == 130);
		}
		end();
	}
}

/* Both queues race for identical IDs. No refill until consumers have joined. */
static void *pop(void *ignored)
{
	unsigned long count = 0;

	rcu_register_thread();
	for (int i = 0; i < d.rx_token_size; i++) {
		struct mt76_txwi_cache *t;
		void *p;

#if DIRECT_RX
		p = mt76_wed_rx_take(&d, i, &t);
#else
		t = mt76_rx_token_release(&d, i);
		p = t ? t->ptr : NULL;
#endif
		if (!p)
			continue;
		assert(p == arena[i]);
		if (t) {
			t->ptr = NULL;
			mt76_put_rxwi(&d, t);
		}
		in_use[fragment(p)] = false;
		count++;
	}
	rcu_unregister_thread();
	return (void *)count;
}

static void concurrent(void)
{
	struct mtk_wed_device *w = begin(1536, 12288);
	struct mt76_queue *q = &d.q_rx[MT_RXQ_BAND1];
	pthread_t a, b;
	void *na, *nb;

	assert(!mt76_wed_init_rx_buf(w, 12288));
	q->buf_offset = 64;
	assert(mt76_dma_rx_fill_buf(&d, q, false) == 1535);
	assert(!pthread_create(&a, NULL, pop, NULL));
	assert(!pthread_create(&b, NULL, pop, NULL));
	assert(!pthread_join(a, &na));
	assert(!pthread_join(b, &nb));
	released = (unsigned long)na + (unsigned long)nb;
	assert(released == 12288 + 1535 && idr_is_empty(&d.rx_token));
	end();
}

static void detached(void)
{
	struct mtk_wed_device *w = begin(16, 130);
	struct mt76_queue *q = &d.q_rx[MT_RXQ_MAIN];

	w->active = false;
	assert(mt76_wed_dma_setup(&d, q, true) == (DIRECT_RX ? -ENODEV : 0));
	assert(mt76_queue_is_wed_rx(q) == DIRECT_RX);
	end();
}

/* 921 keeps posted RXQ tokens and the published BM prefix until the
 * caller has stopped DMA. The original callback empties the whole IDR.
 */
static void verify_failure(int held)
{
	if (WED_CLEANUP) {
		for (int i = 0; i < held; i++)
			assert(idr_find(&d.rx_token, i));
		assert(!idr_find(&d.rx_token, held));
		assert(allocated - released == held);
	} else {
		assert(idr_is_empty(&d.rx_token) && !rxwis && allocated == released);
	}
	end();
}

static void failures(void)
{
	for (int i = 0; i < 130; i++) {
		struct mtk_wed_device *w = begin(16, 130);

		limit = i;
		assert((int)mt76_wed_init_rx_buf(w, 130) == -ENOMEM);
		assert(allocated == i);
		verify_failure(i);
	}
	for (int i = 0; i < 3; i++) {
		struct mtk_wed_device *w = begin(16, 130);

		kmem_cache_set_non_kernel(radix_tree_node_cachep, i);
		assert((int)mt76_wed_init_rx_buf(w, 130) == -ENOMEM);
		verify_failure(allocated - 1);
	}
	struct mtk_wed_device *w = begin(16, 130);
	d.rx_token_size = 65;
	assert((int)mt76_wed_init_rx_buf(w, 130) == -ENOMEM);
	assert(allocated == 66);
	verify_failure(65);

	for (int i = 0; i < 130; i++) {
		w = begin(16, 130);
		for (int q = 0; q < 2; q++)
			assert(mt76_dma_rx_fill_buf(&d, &d.q_rx[qid[q]], false) == 15);
		limit = 30 + i;
		assert((int)mt76_wed_init_rx_buf(w, 130) == -ENOMEM);
		assert(allocated == limit);
		verify_failure(limit);
	}
}

int main(void)
{
	rcu_register_thread();
	radix_tree_init();
	check_queues();
	completion_order();
	for (int ring = 512; ring <= 1536; ring += 512)
		for (int npkt = 4096; npkt <= 12288; npkt += 4096)
			profile(ring, npkt);
	mixed();
	concurrent();
	detached();
	failures();
	radix_tree_cpu_dead(1);
	rcu_barrier();
	assert(!nr_allocated);
	rcu_unregister_thread();
	return 0;
}
