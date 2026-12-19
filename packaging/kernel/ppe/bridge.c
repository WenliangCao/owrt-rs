// SPDX-License-Identifier: GPL-2.0-only
/* Linux lifetime, lock, coherent DMA and opaque allocation primitives. */
#include <linux/dma-mapping.h>
#include <linux/iopoll.h>
#include <linux/random.h>
#include <linux/vmalloc.h>
#include "bridge.h"
#include "../mtk_ppe_regs.h"

static_assert(sizeof(struct ppe_soc) == 8);
static_assert(sizeof(struct ppe_check) == 12);
static_assert(sizeof(struct ppe_image) == 128);
static_assert(sizeof(struct ppe_frame) == 16);
static_assert(sizeof(struct ppe_match) == 64);
static_assert(sizeof(struct ppe_output) == 8);
static_assert(sizeof(struct ppe_action) == 16);
static_assert(sizeof(struct ppe_stats) == 24);
static_assert(sizeof(struct ppe_line) == 96);
static_assert(offsetof(struct ppe_line, etype) == 84);
static_assert(offsetof(struct ppe_match, ingress) == 62);
static_assert(MTK_PPE_ENTRIES == 16384);
static_assert(sizeof(struct mtk_mib_entry) == 16);
static_assert(offsetof(struct mtk_foe_entry, ipv4.ib2) == 16);
static_assert(offsetof(struct mtk_foe_entry, ipv4.l2) == 44);
static_assert(offsetof(struct mtk_foe_entry, ipv6.ib2) == 56);
static_assert(offsetof(struct mtk_foe_entry, ipv6.l2) == 60);
static_assert(offsetof(struct mtk_foe_entry, bridge.ib2) == 20);
static_assert(offsetof(struct mtk_foe_entry, bridge.l2) == 24);
static_assert(offsetof(struct mtk_foe_entry, ipv6.l2.amsdu) == 88);

struct ppe_soc ppe_os_soc(void *p)
{
	return os(p)->soc;
}

static struct ppe_soc describe(const struct mtk_soc_data *s)
{

	return (struct ppe_soc) {
		.version = s->version, .offload = s->offload_version,
		.stride = s->foe_entry_size, .ways = s->hash_offset,
		.accounting = s->has_accounting, .engines = s->ppe_num,
		.old_boundary = IS_ENABLED(CONFIG_SOC_MT7621),
	};
}

static void close_ppe(struct ppe_linux *l)
{
	mutex_lock(&ppe_tc_lock);
	if (!l->closed) {
		WRITE_ONCE(l->closed, true);
		smp_store_release(&l->ppe.rx, NULL);
		debugfs_remove_recursive(l->debug);
		owrt_ppe_lifecycle(&l->ppe, PPE_REMOVE, 0);
	}
	mutex_unlock(&ppe_tc_lock);
}

static void release_ppe(void *data)
{
	struct ppe_linux *l = data;

	close_ppe(l);
	WARN_ON_ONCE(!xa_empty(&l->rules) || !xa_empty(&l->children));
	xa_destroy(&l->rules);
	xa_destroy(&l->children);
	vfree(l->state);
}

int ppe_os_alloc(void *p, size_t state_size, size_t foe, size_t mib)
{
	struct ppe_linux *l = os(p);
	struct device *dev = l->ppe.dev;
	void *ptr;

	/* Probe runs before registration. A failed partial probe unwinds all
	 * managed DMA on the parent driver's error path, never via the CPU VA.
	 */
	ptr = dmam_alloc_coherent(dev, foe, &l->foe_dma, GFP_KERNEL);
	if (!ptr || upper_32_bits(l->foe_dma + foe - 1))
		return -ENOMEM;
	memset(ptr, 0, foe);
	l->ppe.foe_table = ptr;
	if (mib) {
		ptr = dmam_alloc_coherent(dev, mib, &l->mib_dma, GFP_KERNEL);
		if (!ptr || upper_32_bits(l->mib_dma + mib - 1))
			return -ENOMEM;
		memset(ptr, 0, mib);
	}
	l->state = vzalloc(state_size);
	if (!l->state)
		return -ENOMEM;
	/* Internal XArray index zero fits directly in xa_head. The Rust
	 * directory still uses one-based IDs, with zero meaning absent. */
	xa_init_flags(&l->rules, XA_FLAGS_ALLOC);
	xa_init(&l->children);
	spin_lock_init(&l->lock);
	get_random_bytes(&l->salt, sizeof(l->salt));
	return devm_add_action_or_reset(dev, release_ppe, l);
}

void *ppe_os_lock(void *p)
{
	spin_lock_bh(&os(p)->lock);
	return os(p)->state;
}

void ppe_os_unlock(void *p)
{
	spin_unlock_bh(&os(p)->lock);
}

static struct xarray *map(void *p, u32 child)
{
	struct ppe_linux *l = os(p);

	lockdep_assert_held(&l->lock);
	return child ? &l->children : &l->rules;
}

static inline void *xa_load_fast(struct xarray *xa, unsigned long index)
{
	void *entry;

	rcu_read_lock();
	entry = rcu_dereference(xa->xa_head);
	if (!xa_is_node(entry)) {
		if (unlikely(xa_is_internal(entry)))
			goto slow;
		rcu_read_unlock();
		return index == 0 ? entry : NULL;
	}
	{
		struct xa_node *node = xa_to_node(entry);
		unsigned int shift = node->shift;

		if (unlikely((index >> shift) >= XA_CHUNK_SIZE)) {
			rcu_read_unlock();
			return NULL;
		}
		for (;;) {
			entry = rcu_dereference(
				node->slots[(index >> shift) & XA_CHUNK_MASK]);
			if (!shift)
				break;
			if (unlikely(!xa_is_node(entry))) {
				if (unlikely(xa_is_internal(entry)))
					goto slow;
				rcu_read_unlock();
				return NULL;
			}
			node = xa_to_node(entry);
			shift = node->shift;
		}
	}
	if (unlikely(((unsigned long)entry & 3) != 0))
		goto slow;
	rcu_read_unlock();
	return entry;
slow:
	rcu_read_unlock();
	return xa_load(xa, index);
}

void *ppe_os_load(void *p, u32 child, u32 id)
{
	return xa_load_fast(map(p, child), id - 1);
}

/* slot == 0: a completely initialized rule, not yet reachable from the
 * engine directory. Allocate with reclaim under the TC mutex. Nonzero:
 * a bridge child in RX, which cannot sleep or replace a live slot.
 */
u32 ppe_os_insert(void *p, u32 slot, const void *value, size_t size)
{
	struct ppe_linux *l = os(p);
	gfp_t flags = slot ? GFP_ATOMIC : GFP_KERNEL;
	u32 index;
	void *mem;
	int err;

	if (!slot) {
		lockdep_assert_held(&ppe_tc_lock);
		lockdep_assert_not_held(&l->lock);
	} else {
		lockdep_assert_held(&l->lock);
	}
	mem = kmemdup(value, size, flags);
	if (!mem)
		return 0;
	if (slot)
		err = xa_insert(&l->children, slot - 1, mem, flags);
	else
		err = xa_alloc(&l->rules, &index, mem, XA_LIMIT(0, U32_MAX - 1), flags);
	if (err) {
		kfree(mem);
		return 0;
	}
	return slot ?: index + 1;
}

u32 ppe_os_prepare(void *p, const void *value, size_t size, void **out_ptr)
{
	struct ppe_linux *l = os(p);
	u32 index;
	void *mem;
	int err;

	lockdep_assert_held(&ppe_tc_lock);
	lockdep_assert_not_held(&l->lock);
	mem = kmemdup(value, size, GFP_KERNEL);
	if (!mem)
		return 0;
	/* All l->rules writers hold ppe_tc_lock. An empty array places index 0
	 * directly in xa_head with XA_FREE_MARK cleared on the root flags. */
	if (likely(!rcu_dereference_protected(l->rules.xa_head,
					      lockdep_is_held(&ppe_tc_lock)))) {
		l->rules.xa_flags &= ~XA_FLAGS_MARK(XA_FREE_MARK);
		rcu_assign_pointer(l->rules.xa_head, mem);
		*out_ptr = mem;
		return 1;
	}
	err = xa_alloc(&l->rules, &index, mem, XA_LIMIT(0, U32_MAX - 1), GFP_KERNEL);
	if (err) {
		kfree(mem);
		return 0;
	}
	*out_ptr = mem;
	return index + 1;
}

void *ppe_os_take(void *p, u32 child, u32 id)
{
	struct xarray *xa = map(p, child);

	if (id == 1) {
		void *head = rcu_dereference_protected(xa->xa_head,
						       lockdep_is_held(&os(p)->lock));

		if (likely(!xa_is_node(head) && !xa_is_internal(head))) {
			RCU_INIT_POINTER(xa->xa_head, NULL);
			if (!child)
				xa->xa_flags |= XA_FLAGS_MARK(XA_FREE_MARK);
			return head;
		}
	}
	return xa_erase(xa, id - 1);
}

void ppe_os_erase_free(void *p, u32 child, u32 id)
{
	struct xarray *xa = map(p, child);
	void *old;

	if (id == 1) {
		void *head = rcu_dereference_protected(xa->xa_head,
						       lockdep_is_held(&os(p)->lock));

		if (likely(!xa_is_node(head) && !xa_is_internal(head))) {
			RCU_INIT_POINTER(xa->xa_head, NULL);
			if (!child)
				xa->xa_flags |= XA_FLAGS_MARK(XA_FREE_MARK);
			kfree(head);
			return;
		}
	}
	old = xa_erase(xa, id - 1);
	kfree(old);
}

void ppe_os_free(void *mem)
{
	kfree(mem);
}

void ppe_os_salt(void *p, u64 *out)
{
	const hsiphash_key_t *salt = &os(p)->salt;

	out[0] = salt->key[0];
	out[1] = salt->key[1];
}

u32 ppe_os_read(void *p, u32 reg)
{
	return readl(os(p)->ppe.base + reg);
}

void ppe_os_write(void *p, u32 reg, u32 val)
{
	writel(val, os(p)->ppe.base + reg);
}

int ppe_os_poll(void *p, u32 serial_us)
{
	struct mtk_ppe *ppe = p;
	u32 val;
	int err;

	if (serial_us)
		err = readl_poll_timeout_atomic(ppe->base + MTK_PPE_MIB_SER_CR, val,
				!(val & MTK_PPE_MIB_SER_CR_ST), 20, serial_us);
	else
		err = readl_poll_timeout(ppe->base + MTK_PPE_GLO_CFG, val,
				!(val & MTK_PPE_GLO_CFG_BUSY), 20, MTK_PPE_WAIT_TIMEOUT_US);
	if (err)
		dev_err_ratelimited(ppe->dev, "%s table busy\n", serial_us ? "MIB" : "PPE");
	return err;
}

static noinline int poll_mib_slow(struct mtk_ppe *ppe, u32 serial_us)
{
	u32 val;
	int err;

	err = readl_poll_timeout_atomic(ppe->base + MTK_PPE_MIB_SER_CR, val,
			!(val & MTK_PPE_MIB_SER_CR_ST), 20, serial_us);
	if (err)
		dev_err_ratelimited(ppe->dev, "MIB table busy\n");
	return err;
}

static inline int trigger_and_poll_mib(struct mtk_ppe *ppe, u16 slot, u32 serial_us)
{
	writel(MTK_PPE_MIB_SER_CR_ST | slot, ppe->base + MTK_PPE_MIB_SER_CR);
	if (likely(!(readl(ppe->base + MTK_PPE_MIB_SER_CR) & MTK_PPE_MIB_SER_CR_ST)))
		return 0;
	return poll_mib_slow(ppe, serial_us);
}

int ppe_os_mib(void *p, u16 slot, u32 serial_us, u32 read_words, u32 *out)
{
	struct mtk_ppe *ppe = p;
	int err;

	err = trigger_and_poll_mib(ppe, slot, serial_us);
	if (unlikely(err))
		return err;
	if (read_words) {
		out[0] = readl(ppe->base + MTK_PPE_MIB_SER_R0);
		out[1] = readl(ppe->base + MTK_PPE_MIB_SER_R1);
		out[2] = readl(ppe->base + MTK_PPE_MIB_SER_R2);
		out[3] = read_words > 3 ? readl(ppe->base + MTK_PPE_MIB_SER_R3) : 0;
	}
	return 0;
}

void ppe_os_flush(void *p)
{
	void __iomem *reg = os(p)->ppe.base + MTK_PPE_CACHE_CTL;

	writel(readl(reg) | MTK_PPE_CACHE_CTL_CLEAR, reg);
	writel(readl(reg) & ~MTK_PPE_CACHE_CTL_CLEAR, reg);
}

void ppe_os_sleep(void)
{
	usleep_range(10000, 11000);
}

u32 ppe_os_now(void *p)
{
	return mtk_r32(os(p)->ppe.eth, 0x0010);
}

u32 ppe_os_dma(void *p, u32 mib)
{
	return lower_32_bits(mib ? os(p)->mib_dma : os(p)->foe_dma);
}

void ppe_os_fence(void)
{
	dma_wmb();
}

void ppe_os_clear(void *p)
{
	struct mtk_ppe *ppe = p;

	memset(ppe->foe_table, 0, MTK_PPE_ENTRIES * ppe->eth->soc->foe_entry_size);
}

static inline struct mtk_foe_entry *foe_at(const struct ppe_linux *l, u16 slot)
{
	return l->ppe.foe_table + (size_t)slot * l->soc.stride;
}

void ppe_os_header(void *p, u16 slot, u32 value)
{
	WRITE_ONCE(foe_at(os(p), slot)->ib1, value);
}

u32 ppe_os_ib1(void *p, u16 slot)
{
	return READ_ONCE(foe_at(os(p), slot)->ib1);
}

/* Scan a bounded strided window of coherent headers. Only Rust chooses
 * the state mask and interprets the returned slot. No pointer escapes. */
u16 ppe_os_find(void *p, u16 start, u16 end, u32 mask)
{
	struct ppe_linux *l = os(p);
	size_t stride = l->soc.stride;
	void *cursor = l->ppe.foe_table + start * stride;

	for (; start < end; start++, cursor += stride)
		if (READ_ONCE(*(u32 *)cursor) & mask)
			break;
	return start;
}

static inline bool key_words_eq(const u32 *d, const u32 *key, u32 words)
{
	if (likely(words == 4))
		return ((d[0] ^ key[1]) | (d[1] ^ key[2]) | (d[2] ^ key[3])) == 0;
	if (words == 5)
		return ((d[0] ^ key[1]) | (d[1] ^ key[2]) |
			(d[2] ^ key[3]) | (d[3] ^ key[4])) == 0;
	if (words == 10) {
		u32 diff = 0;
		int i;

		for (i = 0; i < 9; i++)
			diff |= d[i] ^ key[i + 1];
		return diff == 0;
	}
	return !memcmp(d, key + 1, (words - 1) * sizeof(u32));
}

static inline void write_foe_body(struct mtk_foe_entry *e, const struct ppe_image *img,
				  size_t entry_size)
{
	if (likely(entry_size == 96))
		__builtin_memcpy(&e->data, &img->word[1], 92);
	else if (entry_size == 80)
		__builtin_memcpy(&e->data, &img->word[1], 76);
	else
		memcpy(&e->data, &img->word[1], entry_size - sizeof(u32));
}

/* Compare in place between the same DMA barriers used by the full
 * snapshot. The CPU never aliases the coherent allocation from Rust. */
struct ppe_check ppe_os_compare(void *p, u16 slot, const u32 *key, u32 words)
{
	struct mtk_foe_entry *e = foe_at(os(p), slot);
	struct ppe_check check;

	check.before = READ_ONCE(e->ib1);
	dma_rmb();
	check.equal = key_words_eq(e->data, key, words);
	dma_rmb();
	check.after = READ_ONCE(e->ib1);
	return check;
}

u32 ppe_os_body(void *p, u16 slot, u32 *out, u32 words)
{
	struct mtk_foe_entry *e = foe_at(os(p), slot);
	const u32 *d = e->data;

	dma_rmb();
	if (likely(words == 4)) {
		out[1] = d[0];
		out[2] = d[1];
		out[3] = d[2];
	} else if (words == 5) {
		out[1] = d[0];
		out[2] = d[1];
		out[3] = d[2];
		out[4] = d[3];
	} else if (words == 10) {
		int i;

		for (i = 0; i < 9; i++)
			out[i + 1] = d[i];
	} else {
		memcpy(out + 1, d, (words - 1) * sizeof(u32));
	}
	dma_rmb();
	return READ_ONCE(e->ib1);
}

u32 ppe_os_unbound(void *p, u16 slot, u32 shift, u32 *out, u32 *now_out)
{
	struct ppe_linux *l = os(p);
	struct mtk_foe_entry *e = foe_at(l, slot);
	u32 first = READ_ONCE(e->ib1);
	u32 code;
	const u32 *d;

	if ((first & ((3u << 28) | (1u << 31))) != (1u << 28))
		return 0;
	code = (first & 0x0fffffffu) >> shift;
	d = e->data;
	dma_rmb();
	if (likely(code == 0 || code == 1 || code == 3)) {
		out[1] = d[0];
		out[2] = d[1];
		out[3] = d[2];
		out[4] = 0;
		out[5] = 0;
		out[6] = 0;
		out[7] = 0;
		out[8] = 0;
		out[9] = 0;
	} else if (code == 4 || code == 5 || code == 7) {
		int i;

		for (i = 0; i < 9; i++)
			out[i + 1] = d[i];
	} else {
		return 0;
	}
	dma_rmb();
	if (unlikely(READ_ONCE(e->ib1) != first))
		return 0;
	*now_out = mtk_r32(l->ppe.eth, 0x0010);
	return first;
}

static inline u32 soc_ib1_mask(struct ppe_soc soc)
{
	u32 shift = soc.version >= 2 ? 23u : 25u;

	return (1u << 30) | ((0x0fffffffu >> shift) << shift);
}

static inline u32 soc_ts_mask(struct ppe_soc soc)
{
	return soc.version >= 2 ? 255u : 32767u;
}

int ppe_os_commit(void *p, u16 slot, const u32 *key, u32 words,
		  const struct ppe_image *img)
{
	struct ppe_linux *l = os(p);
	struct ppe_soc soc = l->soc;
	struct mtk_foe_entry *e = l->ppe.foe_table + (size_t)slot * soc.stride;
	u32 before, after;
	bool eq;

	if (soc.accounting) {
		int err = trigger_and_poll_mib(&l->ppe, slot, 1000);

		if (unlikely(err))
			return err;
	}
	before = READ_ONCE(e->ib1);
	dma_rmb();
	eq = key_words_eq(e->data, key, words);
	dma_rmb();
	after = READ_ONCE(e->ib1);
	if (unlikely(before != after || !eq ||
		     (after & ((3u << 28) | (1u << 31))) != (1u << 28) ||
		     ((after ^ key[0]) & soc_ib1_mask(soc)) != 0))
		return -EAGAIN;
	write_foe_body(e, img, soc.stride);
	wmb();
	WRITE_ONCE(e->ib1, img->word[0]);
	dma_wmb();
	ppe_os_flush(p);
	return 0;
}

int ppe_os_sample(void *p, u16 slot, const u32 *key, u32 flags,
		  struct ppe_sample *out)
{
	struct ppe_linux *l = os(p);
	struct ppe_soc soc = l->soc;
	struct mtk_foe_entry *e = l->ppe.foe_table + (size_t)slot * soc.stride;
	u32 words = flags & 0xffu;
	u32 before, after, s0, s1;
	bool eq;

	before = READ_ONCE(e->ib1);
	dma_rmb();
	eq = key_words_eq(e->data, key, words);
	dma_rmb();
	after = READ_ONCE(e->ib1);
	s0 = (before >> 28) & 3u;
	s1 = (after >> 28) & 3u;
	if (unlikely(before != after &&
		     !((s0 == 2u || s0 == 3u) && (s1 == 2u || s1 == 3u) &&
		       ((before ^ after) & ~(soc_ts_mask(soc) | (3u << 28))) == 0)))
		return 1;
	if (unlikely(!eq || ((after ^ key[0]) & soc_ib1_mask(soc)) != 0 ||
		     (s1 != 2u && s1 != 3u)))
		return 2;
	out->ib1 = after;
	if (flags & (1u << 9))
		out->now = mtk_r32(l->ppe.eth, 0x0010);
	if ((flags & (1u << 8)) && soc.accounting) {
		void __iomem *base = l->ppe.base;
		int err = trigger_and_poll_mib(&l->ppe, slot, 1000);

		if (unlikely(err))
			return err;
		out->mib[0] = readl(base + MTK_PPE_MIB_SER_R0);
		out->mib[1] = readl(base + MTK_PPE_MIB_SER_R1);
		out->mib[2] = readl(base + MTK_PPE_MIB_SER_R2);
		out->mib[3] = soc.version == 3 ? readl(base + MTK_PPE_MIB_SER_R3) : 0;
	}
	return 0;
}

int ppe_os_invalidate(void *p, u16 slot, const u32 *key, u32 words, u32 flush)
{
	struct ppe_linux *l = os(p);
	struct ppe_soc soc = l->soc;
	struct mtk_foe_entry *e = l->ppe.foe_table + (size_t)slot * soc.stride;
	u32 before, after, s0, s1;
	bool eq;

	before = READ_ONCE(e->ib1);
	dma_rmb();
	eq = key_words_eq(e->data, key, words);
	dma_rmb();
	after = READ_ONCE(e->ib1);
	s0 = (before >> 28) & 3u;
	s1 = (after >> 28) & 3u;
	if (unlikely(before != after &&
		     !((s0 == 2u || s0 == 3u) && (s1 == 2u || s1 == 3u) &&
		       ((before ^ after) & ~(soc_ts_mask(soc) | (3u << 28))) == 0)))
		return 0;
	if (unlikely(!eq || ((after ^ key[0]) & soc_ib1_mask(soc)) != 0 ||
		     (s1 != 2u && s1 != 3u)))
		return 0;
	WRITE_ONCE(e->ib1, after & ~(3u << 28));
	if (flush) {
		dma_wmb();
		ppe_os_flush(p);
	}
	return 1;
}

void ppe_os_publish(void *p, u16 slot, const struct ppe_image *img, u32 flush)
{
	struct ppe_linux *l = os(p);
	struct mtk_foe_entry *e = foe_at(l, slot);

	write_foe_body(e, img, l->soc.stride);
	wmb();
	WRITE_ONCE(e->ib1, img->word[0]);
	dma_wmb();
	if (flush)
		ppe_os_flush(p);
}

struct mtk_ppe *mtk_ppe_init(struct mtk_eth *eth, void __iomem *base, int index)
{
	struct ppe_linux *l = devm_kzalloc(eth->dev, sizeof(*l), GFP_KERNEL);

	if (!l)
		return NULL;
	l->ppe.eth = eth;
	l->ppe.dev = eth->dev;
	l->ppe.base = base;
	l->soc = describe(eth->soc);
	if (owrt_ppe_probe(&l->ppe))
		return NULL;
	ppe_linux_debug(&l->ppe, index);
	return &l->ppe;
}

void mtk_ppe_deinit(struct mtk_eth *eth)
{
	int i;

	for (i = 0; i < ARRAY_SIZE(eth->ppe); i++)
		if (eth->ppe[i])
			close_ppe(os(eth->ppe[i]));
}

void mtk_ppe_update_mtu(struct mtk_ppe *p, int mtu)
{
	if (p && !READ_ONCE(os(p)->closed))
		owrt_ppe_lifecycle(p, PPE_MTU, mtu);
}

void mtk_ppe_start(struct mtk_ppe *p)
{
	if (p && !READ_ONCE(os(p)->closed)) {
		int err = owrt_ppe_lifecycle(p, PPE_START, 0);

		smp_store_release(&p->rx, err ? NULL : os(p)->state);
	}
}

bool mtk_ppe_running(struct mtk_ppe *p)
{
	return p && smp_load_acquire(&p->rx);
}

int mtk_ppe_stop(struct mtk_ppe *p)
{
	if (!p || READ_ONCE(os(p)->closed))
		return 0;
	smp_store_release(&p->rx, NULL);
	return owrt_ppe_lifecycle(p, PPE_STOP, 0);
}

int mtk_ppe_prepare_reset(struct mtk_ppe *p)
{
	if (!p || READ_ONCE(os(p)->closed))
		return -EINVAL;
	smp_store_release(&p->rx, NULL);
	return owrt_ppe_lifecycle(p, PPE_RESET, 0);
}

void __mtk_ppe_check_skb(struct mtk_ppe *p, struct sk_buff *skb, u16 slot)
{
	mtk_ppe_check_skb(p, skb, slot);
}
