// SPDX-License-Identifier: GPL-2.0-only
/* Linux lifetime, lock, coherent DMA and opaque allocation primitives. */
#include <linux/dma-mapping.h>
#include <linux/iopoll.h>
#include <linux/random.h>
#include <linux/vmalloc.h>
#include "bridge.h"
#include "../mtk_ppe_regs.h"

static_assert(sizeof(struct ppe_soc) == 8);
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
	const struct mtk_soc_data *s = os(p)->ppe.eth->soc;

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
	xa_init_flags(&l->rules, XA_FLAGS_ALLOC1);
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

void *ppe_os_load(void *p, u32 child, u32 id)
{
	return xa_load(map(p, child), id);
}

/* slot == 0: a completely initialized rule, not yet reachable from the
 * engine directory. Allocate with reclaim under the TC mutex. Nonzero:
 * a bridge child in RX, which cannot sleep or replace a live slot.
 */
u32 ppe_os_insert(void *p, u32 slot, const void *value, size_t size)
{
	struct ppe_linux *l = os(p);
	gfp_t flags = slot ? GFP_ATOMIC : GFP_KERNEL;
	u32 id = slot;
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
		err = xa_insert(&l->children, id, mem, flags);
	else
		err = xa_alloc(&l->rules, &id, mem, XA_LIMIT(1, U32_MAX), flags);
	if (err) {
		kfree(mem);
		return 0;
	}
	return id;
}

void *ppe_os_take(void *p, u32 child, u32 id)
{
	return xa_erase(map(p, child), id);
}

void ppe_os_free(void *mem)
{
	kfree(mem);
}

u32 ppe_os_hash(void *p, const u8 *data, size_t len)
{
	return siphash(data, len, &os(p)->salt);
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

void ppe_os_header(void *p, u16 slot, u32 value)
{
	WRITE_ONCE(mtk_foe_get_entry(p, slot)->ib1, value);
}

u32 ppe_os_ib1(void *p, u16 slot)
{
	return READ_ONCE(mtk_foe_get_entry(p, slot)->ib1);
}

u32 ppe_os_body(void *p, u16 slot, struct ppe_image *out, u32 words)
{
	struct mtk_foe_entry *e = mtk_foe_get_entry(p, slot);

	dma_rmb();
	memcpy(&out->word[1], &e->data, (words - 1) * sizeof(u32));
	dma_rmb();
	return READ_ONCE(e->ib1);
}

void ppe_os_publish(void *p, u16 slot, const struct ppe_image *img)
{
	struct mtk_ppe *ppe = p;
	struct mtk_foe_entry *e = mtk_foe_get_entry(ppe, slot);

	memcpy(&e->data, &img->word[1], ppe->eth->soc->foe_entry_size - sizeof(u32));
	wmb();
	WRITE_ONCE(e->ib1, img->word[0]);
	dma_wmb();
}

struct mtk_ppe *mtk_ppe_init(struct mtk_eth *eth, void __iomem *base, int index)
{
	struct ppe_linux *l = devm_kzalloc(eth->dev, sizeof(*l), GFP_KERNEL);

	if (!l)
		return NULL;
	l->ppe.eth = eth;
	l->ppe.dev = eth->dev;
	l->ppe.base = base;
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
	if (p && !READ_ONCE(os(p)->closed))
		WRITE_ONCE(os(p)->running, !owrt_ppe_lifecycle(p, PPE_START, 0));
}

bool mtk_ppe_running(struct mtk_ppe *p)
{
	return p && READ_ONCE(os(p)->running) && !READ_ONCE(os(p)->closed);
}

int mtk_ppe_stop(struct mtk_ppe *p)
{
	if (!p || READ_ONCE(os(p)->closed))
		return 0;
	WRITE_ONCE(os(p)->running, false);
	return owrt_ppe_lifecycle(p, PPE_STOP, 0);
}

int mtk_ppe_prepare_reset(struct mtk_ppe *p)
{
	if (!p || READ_ONCE(os(p)->closed))
		return -EINVAL;
	WRITE_ONCE(os(p)->running, false);
	return owrt_ppe_lifecycle(p, PPE_RESET, 0);
}

void __mtk_ppe_check_skb(struct mtk_ppe *p, struct sk_buff *skb, u16 slot)
{
	if (skb && mtk_ppe_running(p))
		owrt_ppe_rx(p, skb, slot, (u16)jiffies, HZ / 10);
}
