// SPDX-License-Identifier: GPL-2.0-only
/* ARM64 virt. Only the WED hardware, device context, MMIO and completions
 * are simulated. Linux allocates the pages, IDR, coherent DMA and RXWI.
 */
#include <linux/bitfield.h>
#include <linux/debug_locks.h>
#include <linux/debugfs.h>
#include <linux/seq_file.h>
#include <linux/dma-mapping.h>
#include <linux/idr.h>
#include <linux/kthread.h>
#include <linux/jhash.h>
#include <linux/module.h>
#include <linux/netdevice.h>
#include <linux/skbuff.h>
#include <linux/slab.h>
#include <linux/sort.h>
#include <net/page_pool/helpers.h>
#include "fixture.h"

#if !defined(CONFIG_DMA_API_DEBUG) || !defined(CONFIG_PROVE_LOCKING) || \
    !defined(CONFIG_DEBUG_PAGEALLOC_ENABLE_DEFAULT) || !defined(CONFIG_PAGE_POOL)
#error Use the debug guest from tests/qemu/kernel.sh
#endif

#define mt76_is_mmio(dev) true
#define mt76_npu_device_active(dev) false
#define mt76_npu_queue_cleanup(dev, q) ((void)0)
static bool fail_copy;
static unsigned int attempts;

static __maybe_unused struct sk_buff *test_alloc_skb(unsigned int len, gfp_t flags)
{
	attempts++;
	return fail_copy ? NULL : alloc_skb(len, flags);
}

#define alloc_skb test_alloc_skb
#include "rx.h"
#undef alloc_skb
#include "snapshot.h"

static struct dentry *debug_dir;
static bool direct = DIRECT_RX;
module_param(direct, bool, 0400);

MODULE_LICENSE("GPL");
MODULE_DESCRIPTION("mt76 WED RX token lifetime and Linux page pool checks");
static unsigned int ring, npkt;
static bool coherent;
static bool cleanup = WED_CLEANUP;
static bool repost = REPOST;
module_param(repost, bool, 0400);
module_param(cleanup, bool, 0400);
module_param(ring, uint, 0);
module_param(npkt, uint, 0);
module_param(coherent, bool, 0);
static const int qid[] = { MT_RXQ_MAIN, MT_RXQ_BAND1 };
static struct mt76_dev dev;
static u32 regs[16];
static struct sk_buff *packet;
static atomic_t destroyed = ATOMIC_INIT(0);
static DECLARE_WAIT_QUEUE_HEAD(done);

#define CHECK(test) do { if (!(test)) { \
	pr_err("WED-FAIL line %d %s\n", __LINE__, #test); \
	return -EINVAL; } } while (0)

static void disconnected(void *ptr)
{
	struct page_pool *pool = ptr;

	WARN_ON(pool->pages_state_hold_cnt != atomic_read(&pool->pages_state_release_cnt));
	atomic_inc(&destroyed);
	wake_up(&done);
}

/* Measured only in a stopped test guest, never in the live data path. */
static int pools(bool cold)
{
	unsigned int i;

	for (i = 0; i < 2; i++) {
		struct page_pool *pool = dev.q_rx[qid[i]].page_pool;
		u32 pages = 0, held = pool->pages_state_hold_cnt;
		u32 released = atomic_read(&pool->pages_state_release_cnt);
		unsigned long index;
		struct page *page;

		xa_for_each(&pool->dma_mapped, index, page) {
			CHECK(page->pp == pool);
			pages++;
		}
		CHECK(held - released == pages);
		if (cold)
			CHECK(pages == (ring + (i ? 0 : npkt)) / 2);
		pr_info("WED RX pool=%u cold=%u held=%u released=%u mapped=%u cache=%u\n",
			i, cold, held, released, pages, pool->alloc.count);
	}
	return 0;
}

/* WED disabled. Both full-length data RXQs still allocate their own buffers.
 * These pages are part of the software baseline on both kernels.
 */
static int software(void)
{
	unsigned int i, j;

	for (i = 0; i < 2; i++) {
		struct mt76_queue *q = &dev.q_rx[qid[i]];

		CHECK(q->entry && !mt76_queue_is_wed_rx(q));
		CHECK(mt76_dma_rx_fill(&dev, q, false) == ring - 1);
		for (j = 0; j < ring - 1; j++) {
			struct mt76_queue_entry *entry = &q->entry[j];
			struct page *page = virt_to_head_page(entry->buf);

			CHECK(page->pp == q->page_pool);
			CHECK(entry->dma_addr[0] == page_pool_get_dma_addr(page) +
			      offset_in_page(entry->buf));
		}
	}
	CHECK(idr_is_empty(&dev.rx_token) && list_empty(&dev.rxwi_cache));
	pr_info("WED disabled R=%u software RX slots=%u\n", ring, 2 * (ring - 1));
	return pools(true);
}

static int post(bool refill)
{
	struct mtk_wed_device *w = &dev.mmio.wed;
	u32 n = dev.rx_token_size - 2, rxwi_bytes = 0, slots = 0, i;

	CHECK(idr_is_empty(&dev.rx_token));
	memset(w->rx_buf_ring.desc, 0, npkt * sizeof(struct mtk_wed_bm_desc));
	for (i = 0; i < 2; i++) {
		struct mt76_queue *q = &dev.q_rx[qid[i]];

#if WED_CLEANUP
		if (refill) {
			CHECK(!q->queued);
			CHECK(!mt76_dma_rx_reset(&dev, qid[i]));
			CHECK(q->queued == ring - 1 && !q->rx_head);
		} else
#endif
		{
			q->head = q->tail = q->queued = 0;
			CHECK(mt76_dma_rx_fill(&dev, q, false) == ring - 1);
		}
		if (q->entry)
			slots += ring * sizeof(*q->entry);
	}
	CHECK(!mt76_wed_init_rx_buf(w, npkt));
	/* Decode every live ID independently and compare to the actual DMA
	 * address in the descriptor, including the page's second fragment.
	 */
	for (i = 0; i < n; i++) {
		void *entry = idr_find(&dev.rx_token, i), *p;
		struct page *page;
		u32 token, addr;

		CHECK(entry && xa_pointer_tag(entry) == DIRECT_RX);
		if (DIRECT_RX) {
			p = xa_untag_pointer(entry);
		} else {
			struct mt76_txwi_cache *t = entry;

			rxwi_bytes += ksize(t);
			p = t->ptr;
		}
		if (i < 2 * (ring - 1)) {
			struct mt76_queue *q = &dev.q_rx[qid[i / (ring - 1)]];
			struct mt76_desc *d = &q->desc[i % (ring - 1)];

			addr = le32_to_cpu(d->buf0);
			token = le32_to_cpu(d->buf1);
		} else {
			struct mtk_wed_bm_desc *d = &w->rx_buf_ring.desc[i - 2 * (ring - 1)];

			addr = le32_to_cpu(d->buf0);
			token = le32_to_cpu(d->token);
		}
		if (packet) {
			CHECK(p != packet->head);
			CHECK(p != skb_frag_address(&skb_shinfo(packet)->frags[0]));
		}
		page = virt_to_head_page(p);
		CHECK(page_pool_get_dma_addr(page) + offset_in_page(p) == addr);
		CHECK(FIELD_GET(MT_DMA_CTL_TOKEN, token) == i);
		CHECK(offset_in_page(p) == 0 || offset_in_page(p) == 2048);
	}
	CHECK(rxwi_bytes == (DIRECT_RX ? 0 : n * 64));
	CHECK(slots == (DIRECT_RX ? 0 : 2 * ring * 40));
	pr_info("WED RX direct=%d R=%u N=%u live=%u RXWI=%u slot_requests=%u\n",
		DIRECT_RX, ring, npkt, n, rxwi_bytes, slots);
	return pools(!refill);
}

/* Hardware may complete a buffer from either queue or the BM, independently
 * of the token originally posted at this descriptor slot.
 */
static int complete_one(struct mt76_queue *q, unsigned int token)
{
	struct mt76_desc *d = &q->desc[q->tail];
	void *p, *entry = idr_find(&dev.rx_token, token);
	bool more, drop;
	int len;

	CHECK(entry);
	d->buf1 = cpu_to_le32(FIELD_PREP(MT_DMA_CTL_TOKEN, token));
	d->ctrl = cpu_to_le32(MT_DMA_CTL_LAST_SEC0 | MT_DMA_CTL_DMA_DONE |
			      FIELD_PREP(MT_DMA_CTL_SD_LEN0, 64));
	p = mt76_dma_dequeue(&dev, q, false, &len, NULL, &more, &drop);
	CHECK(p && !more && !drop && len == 64 && !idr_find(&dev.rx_token, token));
	if (DIRECT_RX)
		CHECK(p == xa_untag_pointer(entry));
	mt76_put_page_pool_buf(p, false);
	CHECK(mt76_dma_rx_fill(&dev, q, false) == 1);
	CHECK(idr_find(&dev.rx_token, token));
	return 0;
}

static int complete_and_refill(void)
{
	unsigned int i;

	for (i = 0; i < 4 * ring; i++)
		CHECK(!complete_one(&dev.q_rx[qid[i & 1]], dev.rx_token_size - 3 - i));
	return pools(false);
}

/* Each CPU owns one queue, but adjacent BM fragments share a DMA page
 * and both pollers allocate from the same IDR. A refill may reuse the
 * other CPU's just-released token. Only check the full ID set at join.
 */
struct poller {
	struct completion ready, done;
	struct completion *start;
	unsigned int band;
	int result;
};

static int drain_bm(unsigned int band)
{
	struct mt76_queue *q = &dev.q_rx[qid[band]];
	unsigned int i;

	for (i = band; i < npkt; i += 2) {
		struct mt76_desc *d = &q->desc[q->tail];
		u32 token = 2 * (ring - 1) + i;
		void *expected, *buf, *entry;
		bool more, drop = false;
		int len;

		/* Neither poller has yet consumed this ID. Sample its fragment
		 * before returning the RXWI, which can be reused immediately.
		 */
		spin_lock_bh(&dev.rx_token_lock);
		entry = idr_find(&dev.rx_token, token);
		spin_unlock_bh(&dev.rx_token_lock);
		CHECK(entry);
		expected = DIRECT_RX ? xa_untag_pointer(entry) :
			((struct mt76_txwi_cache *)entry)->ptr;
		d->buf1 = cpu_to_le32(FIELD_PREP(MT_DMA_CTL_TOKEN, token));
		d->ctrl = cpu_to_le32(MT_DMA_CTL_LAST_SEC0 | MT_DMA_CTL_DMA_DONE |
				      FIELD_PREP(MT_DMA_CTL_SD_LEN0, 64));
		buf = mt76_dma_dequeue(&dev, q, false, &len, NULL, &more, &drop);
		CHECK(buf && buf == expected && !more && !drop && len == 64);
		mt76_put_page_pool_buf(buf, false);
		CHECK(mt76_dma_rx_fill(&dev, q, false) == 1);
		cond_resched();
	}
	CHECK(q->queued == ring - 1);
	return 0;
}

static int poll_band(void *data)
{
	struct poller *p = data;

	complete(&p->ready);
	wait_for_completion(p->start);
	p->result = drain_bm(p->band);
	kthread_complete_and_exit(&p->done, 0);
}

static int concurrent_refill(void)
{
	DECLARE_COMPLETION_ONSTACK(start);
	struct poller p[2];
	unsigned int i, created;

	CHECK(cpu_online(0) && cpu_online(1));
	for (created = 0; created < ARRAY_SIZE(p); created++) {
		struct poller *worker = &p[created];
		struct task_struct *task;

		worker->band = created;
		worker->start = &start;
		init_completion(&worker->ready);
		init_completion(&worker->done);
		task = kthread_create(poll_band, worker, "wed-rx/%u", created);
		if (IS_ERR(task))
			break;
		kthread_bind(task, created);
		wake_up_process(task);
		wait_for_completion(&worker->ready);
	}
	complete_all(&start);
	for (i = 0; i < created; i++)
		wait_for_completion(&p[i].done);
	CHECK(created == ARRAY_SIZE(p) && !p[0].result && !p[1].result);
	for (i = 0; i < dev.rx_token_size; i++)
		CHECK(!!idr_find(&dev.rx_token, i) == (i < dev.rx_token_size - 2));
	pr_info("WED dual CPU RX direct=%d completed %u shared BM tokens\n", DIRECT_RX, npkt);
	return pools(false);
}

/* A fixture RX check runs after DMA sync and before skb construction.
 * Inspect the same bytes again after refill. Do not write to DMA memory.
 */
static unsigned int received_bytes, frame_len = 64;
static u32 payload_hash;
static bool copy_small;

static bool inspect_data(void *m, void *data, int len)
{
	WARN_ON(m != &dev || len != frame_len);
	payload_hash = jhash(data, len, payload_hash);
	received_bytes += len;
	return true;
}

static struct sk_buff_head retained;

static void queue_packet(void *m, int idx, struct sk_buff *skb, u32 *info)
{
	WARN_ON(m != &dev || idx != MT_RXQ_BAND1 || skb->pp_recycle == copy_small ||
		skb->len != frame_len || *(u32 *)skb->cb != *info);
	__skb_queue_tail(&retained, skb);
}

/* Both pools have one half-filled page after the odd-sized data fill.
 * Complete only upper fragments via BAND1. The lower halves remain live
 * while replacement buffers come from new pages. Repeat on replacements.
 */
static int split(unsigned int step, bool deliver)
{
	struct mt76_queue *q = &dev.q_rx[MT_RXQ_BAND1];
	unsigned int i = 0;

	while (i < npkt) {
		unsigned int n, start = i, first = q->head, j;
		int received;

		for (n = 0; i < npkt && n < NAPI_POLL_WEIGHT; i += step, n++) {
			struct mt76_desc *d = &q->desc[(q->tail + n) % ring];
			u32 token = 2 * (ring - 1) + i;
			void *entry = idr_find(&dev.rx_token, token);
			void *buf;

			CHECK(entry);
			buf = DIRECT_RX ? xa_untag_pointer(entry) :
				((struct mt76_txwi_cache *)entry)->ptr;
			CHECK(offset_in_page(buf) == 2048);
			d->buf1 = cpu_to_le32(FIELD_PREP(MT_DMA_CTL_TOKEN, token) |
					      (deliver ? 0 : MT_DMA_CTL_WO_DROP));
			d->ctrl = cpu_to_le32(MT_DMA_CTL_LAST_SEC0 | MT_DMA_CTL_DMA_DONE |
					      FIELD_PREP(MT_DMA_CTL_SD_LEN0, frame_len));
		}
		/* Dropped frames consume no budget. Check the refill index
		 * and every reposted descriptor after the batch.
		 */
		local_bh_disable();
		received = mt76_dma_rx_process(&dev, q, NAPI_POLL_WEIGHT);
		local_bh_enable();
		CHECK(received == (deliver ? n : 0));
		CHECK(q->queued == ring - 1 && q->head == (first + n) % ring);
		for (j = 0; j < n; j++) {
			u32 token = 2 * (ring - 1) + start + j * step;
			struct mt76_desc *d = &q->desc[(first + j) % ring];
			void *entry = idr_find(&dev.rx_token, token);
			void *buf;

			CHECK(entry);
			buf = DIRECT_RX ? xa_untag_pointer(entry) :
				((struct mt76_txwi_cache *)entry)->ptr;
			CHECK(FIELD_GET(MT_DMA_CTL_TOKEN, le32_to_cpu(d->buf1)) == token);
			CHECK(le32_to_cpu(d->buf0) == page_pool_get_dma_addr(virt_to_head_page(buf)) +
			      offset_in_page(buf));
		}
	}
	return 0;
}

#if WED_CLEANUP
/* Deliberately cap the ID space after two RXQs and a prefix of the BM.
 * No entry may disappear until the caller confirms that DMA has stopped.
 */
static int exhaust(void)
{
	unsigned int count = (ring - 1) * 2 + 65, i;

	CHECK(idr_is_empty(&dev.rx_token));
	for (i = 0; i < 2; i++) {
		struct mt76_queue *q = &dev.q_rx[qid[i]];

		CHECK(!mt76_dma_rx_reset(&dev, qid[i]));
		CHECK(q->queued == ring - 1);
	}
	dev.rx_token_size = count;
	CHECK((int)mt76_wed_init_rx_buf(&dev.mmio.wed, npkt) == -ENOMEM);
	for (i = 0; i < count; i++)
		CHECK(idr_find(&dev.rx_token, i));
	CHECK(!idr_find(&dev.rx_token, count));
	pr_info("WED RX start failure retained %u posted IDs and DMA mappings until stop\n",
		count);
	dev.rx_token_size = npkt + 2 * ring;
	return 0;
}
#endif

/* Hold a cloned packet spanning the two page pools beyond reset and
 * teardown. No synthetic payload is written to a live DMA mapping.
 */
static void receive(void *m, int idx, struct sk_buff *skb, u32 *info)
{
	WARN_ON(m != &dev || idx != MT_RXQ_BAND1 || packet);
	packet = skb;
}

static int retain_packet(void)
{
	static typeof(*dev.drv) drv = { .rx_skb = receive };
	struct mt76_queue *q = &dev.q_rx[MT_RXQ_BAND1];
	struct sk_buff *clone;
	void *parts[2];
	unsigned int before = attempts, len = copy_small ? 64 : 128;
	int i, count;

	dev.drv = &drv;
	for (i = 0; i < 2; i++) {
		u32 token = i * (ring - 1);
		struct mt76_desc *d;
		void *entry = idr_find(&dev.rx_token, token);

		CHECK(entry);
		parts[i] = DIRECT_RX ? xa_untag_pointer(entry) :
			((struct mt76_txwi_cache *)entry)->ptr;
		CHECK(virt_to_head_page(parts[i])->pp == dev.q_rx[qid[i]].page_pool);
		d = &q->desc[(q->tail + i) % ring];
		d->buf1 = cpu_to_le32(FIELD_PREP(MT_DMA_CTL_TOKEN, token));
		d->ctrl = cpu_to_le32(MT_DMA_CTL_DMA_DONE | (i ? MT_DMA_CTL_LAST_SEC0 : 0) |
				      FIELD_PREP(MT_DMA_CTL_SD_LEN0, len));
	}
	local_bh_disable();
	count = mt76_dma_rx_process(&dev, q, NAPI_POLL_WEIGHT);
	local_bh_enable();
	CHECK(attempts == before);
	CHECK(count == 1 && !q->rx_head && q->queued == ring - 1);
	CHECK(packet && packet->pp_recycle && packet->head == parts[0] && packet->len == 2 * len);
	CHECK(skb_shinfo(packet)->nr_frags == 1 && packet->data_len == len);
	CHECK(skb_frag_address(&skb_shinfo(packet)->frags[0]) == parts[1]);
	clone = skb_clone(packet, GFP_KERNEL);
	CHECK(clone && clone->pp_recycle);
	consume_skb(packet);
	packet = clone;
#if WED_CLEANUP
	/* Leave an unfinished packet in the driver at reset too. */
	q->desc[q->tail].buf1 = cpu_to_le32(FIELD_PREP(MT_DMA_CTL_TOKEN, 1));
	q->desc[q->tail].ctrl = cpu_to_le32(MT_DMA_CTL_DMA_DONE |
					    FIELD_PREP(MT_DMA_CTL_SD_LEN0, len));
	local_bh_disable();
	count = mt76_dma_rx_process(&dev, q, NAPI_POLL_WEIGHT);
	local_bh_enable();
	CHECK(attempts == before);
	CHECK(count == 1 && q->rx_head && q->rx_head->pp_recycle);
#endif
	return 0;
}

static int detach(void)
{
	struct mt76_queue *q = &dev.q_rx[MT_RXQ_BAND1];
	struct mtk_wed_device *w = &dev.mmio.wed;

	if (!npkt) {
		unsigned int i;

		for (i = 0; i < 2; i++) {
			q = &dev.q_rx[qid[i]];
			mt76_dma_rx_cleanup(&dev, q);
			page_pool_destroy(q->page_pool);
		}
		CHECK(wait_event_timeout(done, atomic_read(&destroyed) == 2, 5 * HZ));
		return 0;
	}

	/* Simulate a BAND1 completion which holds MAIN's last BM fragment. */
	q->desc[0].buf1 = w->rx_buf_ring.desc[npkt - 1].token;
#if WED_CLEANUP
	w->active = false;
	mt76_wed_dma_cleanup(&dev, true);
	CHECK(!dev.mmio.wed_queues && !dev.q_rx[MT_RXQ_MAIN].queued && !q->queued);
#else
	struct mt76_queue *main = &dev.q_rx[MT_RXQ_MAIN];
	struct mt76_txwi_cache *t = idr_find(&dev.rx_token, dev.rx_token_size - 3);
	struct page *page;
	unsigned long id;

	CHECK(t);
	page = virt_to_head_page(t->ptr);
	id = (page->pp_magic & PP_DMA_INDEX_MASK) >> PP_DMA_INDEX_SHIFT;
	CHECK(page->pp == main->page_pool && id);
	CHECK(xa_load(&main->page_pool->dma_mapped, id) == page);
	mt76_dma_rx_cleanup(&dev, main);
	page_pool_destroy(main->page_pool);
	/* Check the counterexample without issuing sync after unmap. */
	CHECK(idr_find(&dev.rx_token, dev.rx_token_size - 3) == t);
	CHECK(!xa_load(&main->page_pool->dma_mapped, id));
	pr_info("WED MAIN mapping gone before BAND1 cleanup (baseline)\n");
	q->desc[0].buf1 = cpu_to_le32(FIELD_PREP(MT_DMA_CTL_TOKEN, ring - 1));
	mt76_dma_rx_cleanup(&dev, q);
	page_pool_destroy(q->page_pool);
	CHECK(!idr_is_empty(&dev.rx_token));
	mt76_wed_release_rx_buf(w);
#endif
	if (packet) {
		/* Stop unmaps all DMA, including pages with live skb users.
		 * Only their last reference lets both pools finally disconnect.
		 */
		CHECK(!atomic_read(&destroyed));
		CHECK(xa_empty(&dev.q_rx[MT_RXQ_MAIN].page_pool->dma_mapped));
		CHECK(xa_empty(&dev.q_rx[MT_RXQ_BAND1].page_pool->dma_mapped));
		consume_skb(packet);
		packet = NULL;
		pr_info("WED RX released a cross-pool skb clone after stop and DMA unmap\n");
	}
	CHECK(wait_event_timeout(done, atomic_read(&destroyed) == 2, 5 * HZ));
	return 0;
}

static int control(const char *text, const struct kernel_param *kp)
{
	CHECK(debug_locks && dev.dma_dev && !atomic_read(&destroyed));
	if (sysfs_streq(text, "detach")) {
		debugfs_remove(debug_dir);
		return detach();
	}
	if (!npkt) {
		CHECK(sysfs_streq(text, "post"));
		return software();
	}
	if (sysfs_streq(text, "post") || sysfs_streq(text, "repost"))
		return post(sysfs_streq(text, "repost"));
	if (sysfs_streq(text, "run"))
		return complete_and_refill();
	if (sysfs_streq(text, "concurrent"))
		return concurrent_refill();
	if (sysfs_streq(text, "retain"))
		return retain_packet();
	if (sysfs_streq(text, "deliver") || sysfs_streq(text, "copy") ||
	    sysfs_streq(text, "fallback") || sysfs_streq(text, "limit") ||
	    sysfs_streq(text, "over")) {
		static typeof(*dev.drv) drv = { .rx_skb = queue_packet, .rx_check = inspect_data };
		u32 hash = 0, head_bytes = 0, truesize = 0;
		struct sk_buff *skb;

		if (sysfs_streq(text, "limit"))
			frame_len = 192;
		if (sysfs_streq(text, "over"))
			frame_len = 193;
		copy_small = sysfs_streq(text, "copy") || sysfs_streq(text, "limit");
		fail_copy = sysfs_streq(text, "fallback");
		dev.drv = &drv;
		skb_queue_head_init(&retained);
		CHECK(!split(2, true));
		CHECK(skb_queue_len(&retained) == npkt / 2);
		skb_queue_walk(&retained, skb) {
			struct page *page = virt_to_head_page(skb->head);

			hash = jhash(skb->data, skb->len, hash);
			truesize += skb->truesize;
			if (copy_small) {
				CHECK(!skb->head_frag && !skb->pp_recycle);
				head_bytes += ksize(skb->head);
				continue;
			}
			CHECK(page->pp == dev.q_rx[MT_RXQ_MAIN].page_pool);
			CHECK(offset_in_page(skb->head) == 2048);
		}
		CHECK(hash == payload_hash && received_bytes == npkt / 2 * frame_len);
		CHECK(attempts == (copy_small || fail_copy ? npkt / 2 : 0));
		pr_info("WED RX copy=%d failed=%d attempts=%u len=%u bytes=%u head_bytes=%u truesize=%u\n",
			copy_small, fail_copy, attempts, frame_len, received_bytes, head_bytes, truesize);
		return pools(false);
	}
	if (sysfs_streq(text, "drain")) {
		CHECK(idr_is_empty(&dev.rx_token) && skb_queue_len(&retained) == npkt / 2);
		skb_queue_purge(&retained);
		for (int i = 0; i < 2; i++) {
			struct page_pool *pool = dev.q_rx[qid[i]].page_pool;
			struct page *frag = netmem_to_page(pool->frag_page);
			unsigned int recycled = copy_small && i == 1 && ring == 512 ? 255 : 256;

			CHECK(!pool->alloc.count && frag && frag->pp == pool);
			CHECK(mt76_rx_recycled(&pool->ring) == recycled);
			CHECK(pool->pages_state_hold_cnt -
			      atomic_read(&pool->pages_state_release_cnt) == recycled + 1);
		}
		return pools(false);
	}
	if (sysfs_streq(text, "split")) {
		CHECK(!split(2, false));
		return pools(false);
	}
	if (sysfs_streq(text, "repeat")) {
		unsigned int step;

		for (step = 4; npkt % step == 0 && (npkt / step) >= 2; step *= 2)
			CHECK(!split(step, false));
		return pools(false);
	}
#if WED_CLEANUP
	if (sysfs_streq(text, "exhaust"))
		return exhaust();
	if (sysfs_streq(text, "stall")) {
		mt76_wed_dma_cleanup(&dev, false);
		CHECK(dev.mmio.wed_queues && !idr_is_empty(&dev.rx_token));
		CHECK(!atomic_read(&destroyed));
		return 0;
	}
#endif
	CHECK(sysfs_streq(text, "reset"));
	mt76_wed_release_rx_buf(&dev.mmio.wed);
	mt76_wed_release_rx_buf(&dev.mmio.wed);
	CHECK(idr_is_empty(&dev.rx_token) && list_empty(&dev.rxwi_cache));
#if WED_CLEANUP
	clear_posted(&dev);
#endif
	return pools(false);
}

static const struct kernel_param_ops control_ops = { .set = control };
module_param_cb(action, &control_ops, NULL, 0200);

static int __init install(void)
{
	struct mtk_wed_device *w = &dev.mmio.wed;
	dma_addr_t dma;
	int i;

	CHECK(ring == 512 || ring == 1024 || ring == 1536);
	CHECK((!npkt && ring == 1536) || npkt == 4096 || npkt == 8192 || npkt == 12288);
	dev.dev = dev.dma_dev = root_device_register("wed-rx");
	CHECK(!IS_ERR(dev.dev));
	dev.dev->dma_coherent = coherent;
	CHECK(!dma_coerce_mask_and_coherent(dev.dev, DMA_BIT_MASK(32)));
	dev.rev = 0x79810000;
	dev.mmio.regs = regs;
	dev.rx_token_size = npkt ? npkt + 2 * ring : 0;
	spin_lock_init(&dev.rx_token_lock);
	spin_lock_init(&dev.wed_lock);
	INIT_LIST_HEAD(&dev.rxwi_cache);
	idr_init(&dev.rx_token);
	if (npkt) {
		w->active = true;
		w->version = 2;
		w->wlan.ax_rx_ring_size = ring;
		w->rx_buf_ring.desc = dmam_alloc_coherent(dev.dev, 65536 * sizeof(struct mtk_wed_bm_desc),
							 &dma, GFP_KERNEL);
		CHECK(w->rx_buf_ring.desc);
	}
	for (i = 0; i < 2; i++) {
		struct mt76_queue *q = &dev.q_rx[qid[i]];

		if (npkt) {
			q->flags = MT_WED_Q_RX(i);
			q->wed = w;
		}
		CHECK(!mt76_dma_alloc_queue(&dev, q, i, ring, MT_RX_BUF_SIZE, 0));
		CHECK(!q->page_pool->disconnect);
		q->page_pool->disconnect = disconnected;
	}
	dev_set_drvdata(dev.dev, &dev);
	debug_dir = debugfs_create_dir("wed-rx", NULL);
	CHECK(!IS_ERR_OR_NULL(debug_dir));
	debugfs_create_devm_seqfile(dev.dev, "rx-memory", debug_dir, mt76_rx_memory_read);
	return 0;
}

static void __exit uninstall(void)
{
	WARN_ON(atomic_read(&destroyed) != 2 || !idr_is_empty(&dev.rx_token));
	idr_destroy(&dev.rx_token);
	root_device_unregister(dev.dev);
}
module_init(install);
module_exit(uninstall);
