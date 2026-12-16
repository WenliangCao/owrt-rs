// SPDX-License-Identifier: GPL-2.0-only
/* Only replace the Linux primitives used by the two real implementations. */
#pragma once
#include <assert.h>
#include <errno.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdbool.h>

#define __iomem
#define __packed __attribute__((packed))
#define ETH_ALEN 6
#define ETH_HLEN 14
#define VLAN_HLEN 4
#define BIT(x) (1UL << (x))
#define GENMASK(high,low) ((BIT(high + 1) - 1) & ~(BIT(low) - 1))
#define FIELD_PREP(mask,x) (((u64)(x) << __builtin_ctzl(mask)) & (mask))
#define FIELD_GET(mask,x) (((x) & (mask)) >> __builtin_ctzl(mask))
#define ARRAY_SIZE(a) (sizeof(a) / sizeof((a)[0]))
#define IS_ENABLED(opt) (opt)
#define GFP_KERNEL 0
#define container_of(ptr,type,member) ((type *)((char *)(ptr) - offsetof(type, member)))

typedef uint8_t u8;
typedef int8_t s8;
typedef uint16_t u16;
typedef uint32_t u32;
typedef uint64_t u64, dma_addr_t;
struct hlist_node { void *next, **prev; };
struct hlist_head { void *first; };
struct rhash_head { void *next; };
struct rhashtable { bool live; };
struct rhashtable_params { size_t head_offset, key_offset, key_len; bool automatic_shrinking; };
struct device;
struct mtk_eth;
#include "types.h"
#include "mtk_ppe_regs.h"

struct mtk_soc_data {
	u16 foe_entry_size;
	u8 version, hash_offset, offload_version;
	bool has_accounting;
};
struct mtk_eth {
	const struct mtk_soc_data *soc;
	struct device *dev;
	struct mtk_ppe *ppe[3];
};
static bool CONFIG_SOC_MT7621;
static bool mtk_is_netsys_v2_or_greater(struct mtk_eth *eth) { return eth->soc->version >= 2; }
static bool mtk_is_netsys_v3_or_greater(struct mtk_eth *eth) { return eth->soc->version >= 3; }
static struct mtk_foe_entry *mtk_foe_get_entry(struct mtk_ppe *ppe, u16 i)
{
	assert(i < MTK_PPE_ENTRIES);
	return ppe->foe_table + i * ppe->eth->soc->foe_entry_size;
}

struct allocation { void *ptr; size_t size; dma_addr_t dma; bool managed; };
struct device {
	struct allocation memory[24];
	unsigned count, attempt, fail_at, live_hash, live_debug;
	dma_addr_t foe, mib;
};
static struct device *dev;
static bool failing(void) { return ++dev->attempt == dev->fail_at; }
static void *allocate(size_t size, dma_addr_t *dma, bool managed)
{
	if (failing())
		return NULL;
	assert(dev->count < ARRAY_SIZE(dev->memory));
	void *p = calloc(1, size);
	assert(p);
	if (dma)
		*dma = size == MTK_PPE_ENTRIES * 16 ? dev->mib : dev->foe;
	dev->memory[dev->count++] = (struct allocation){ p, size, dma ? *dma : 0, managed };
	return p;
}
static void release(void *p, size_t size, dma_addr_t dma)
{
	if (!p)
		return;
	for (unsigned i = 0; i < dev->count; i++) {
		struct allocation *a = &dev->memory[i];
		if (a->ptr != p)
			continue;
		assert(!a->managed && (!size || size == a->size) && dma == a->dma);
		free(a->ptr);
		a->ptr = NULL;
		return;
	}
	assert(0 && "double or unrelated release");
}
#define devm_kzalloc(d,n,g) allocate(n, NULL, true)
#define dmam_alloc_coherent(d,n,dma,g) allocate(n, dma, true)
#define dma_alloc_coherent(d,n,dma,g) allocate(n, dma, false)
#define kvcalloc(n,s,g) allocate((n) * (s), NULL, false)
#define kvfree(p) release(p, 0, 0)
#define dma_free_coherent(d,n,p,dma) release(p, n, dma)
static int rhashtable_init(struct rhashtable *table, const struct rhashtable_params *params)
{
	assert(!table->live && params->key_len == 14);
	if (failing())
		return -ENOMEM;
	table->live = true;
	dev->live_hash++;
	return 0;
}
static void rhashtable_destroy(struct rhashtable *table)
{
	assert(table->live && dev->live_hash);
	table->live = false;
	dev->live_hash--;
}
int mtk_ppe_debugfs_init(struct mtk_ppe *ppe, int index)
{
	assert(ppe->foe_flow && ppe->foe_table && ppe->l2_flows.live);
	assert(!ppe->accounting || (ppe->acct_table && ppe->mib_table));
	assert(!ppe->running && index >= 0 && index < 3);
	dev->live_debug++;
	return 0;
}
void mtk_ppe_debugfs_remove(struct mtk_ppe *ppe)
{
	assert(dev->live_debug && ppe->l2_flows.live && ppe->foe_table);
	dev->live_debug--;
}
static bool held;
static void spin_lock_init(bool *lock) { *lock = false; }
static void spin_lock_bh(bool *lock) { assert(!held && !*lock); held = *lock = true; }
static void spin_unlock_bh(bool *lock) { assert(held && *lock); held = *lock = false; }
#define lockdep_assert_held(lock) assert(held && *(lock))

enum op { READ, WRITE, SLEEP, POLL, ATOMIC, ERROR };
struct event { enum op op; u32 off, value, timeout; };
struct bus {
	u32 regs[256];
	struct event events[64];
	unsigned used;
	bool timeout, mib_timeout;
};
static struct bus *bus;
static void event(enum op op, u32 off, u32 value, u32 timeout)
{
	assert(bus->used < ARRAY_SIZE(bus->events));
	bus->events[bus->used++] = (struct event){ op, off, value, timeout };
}
static u32 offset(void *addr)
{
	size_t off = (char *)addr - (char *)bus->regs;
	assert(off % 4 == 0 && off < sizeof(bus->regs));
	return off;
}
static u32 readl(void *addr)
{
	event(READ, offset(addr), *(u32 *)addr, 0);
	return *(u32 *)addr;
}
static void writel(u32 value, void *addr)
{
	event(WRITE, offset(addr), value, 0);
	*(u32 *)addr = value;
}
static void usleep_range(unsigned long lo, unsigned long hi)
{
	assert(!held);
	event(SLEEP, 0, lo, hi);
}
#define dev_err(dev,...) event(ERROR, 0, 0, 0)
static u32 sample(void *addr, bool atomic, u32 delay, u32 timeout)
{
	assert(held == atomic);
	event(atomic ? ATOMIC : POLL, offset(addr), delay, timeout);
	u32 mask = offset(addr) == MTK_PPE_MIB_SER_CR ? MTK_PPE_MIB_SER_CR_ST : MTK_PPE_GLO_CFG_BUSY;
	u32 *reg = addr;
	bool stuck = bus->timeout || (bus->mib_timeout && offset(addr) == MTK_PPE_MIB_SER_CR);
	*reg = (*reg & ~mask) | (stuck ? mask : 0);
	return *reg;
}
#define readl_poll_timeout(a,v,c,d,t) ((v) = sample(a, false, d, t), (c) ? 0 : -ETIMEDOUT)
#define readl_poll_timeout_atomic(a,v,c,d,t) ((v) = sample(a, true, d, t), (c) ? 0 : -ETIMEDOUT)
