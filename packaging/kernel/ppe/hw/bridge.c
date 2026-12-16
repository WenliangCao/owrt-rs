// SPDX-License-Identifier: GPL-2.0-only
/* Linux allocation, lock, polling and MMIO primitives for the PPE. */
#include <linux/iopoll.h>
#include <linux/platform_device.h>
#include "bridge.h"
#include "../../mtk_ppe_regs.h"

static_assert(ARRAY_SIZE(((struct mtk_eth *)0)->ppe) == 3);
static_assert(MTK_PPE_ENTRIES == 16384);
static_assert(sizeof(struct mtk_mib_entry) == 16);
static_assert(offsetof(struct mtk_foe_accounting, packets) == 8);
static_assert(sizeof(struct mtk_foe_accounting) == 16);
static_assert(sizeof(struct ppe_layout) == 6);
static_assert(sizeof(struct ppe_tables) == 24);

const struct rhashtable_params mtk_flow_l2_ht_params = {
	.head_offset = offsetof(struct mtk_flow_entry, l2_node),
	.key_offset = offsetof(struct mtk_flow_entry, data.bridge),
	.key_len = offsetof(struct mtk_foe_bridge, key_end),
	.automatic_shrinking = true,
};

struct ppe_owner {
	struct mtk_ppe ppe;
	bool active; /* RTNL or exclusive probe/remove */
	bool pending; /* flow_lock */
};

struct mtk_ppe *ppe_hw_new(struct mtk_eth *eth, void __iomem *base)
{
	struct ppe_owner *owner = devm_kzalloc(eth->dev, sizeof(*owner), GFP_KERNEL);
	struct mtk_ppe *ppe;

	if (!owner)
		return NULL;
	ppe = &owner->ppe;
	spin_lock_init(&ppe->flow_lock);
	ppe->eth = eth;
	ppe->dev = eth->dev;
	ppe->base = base;
	ppe->version = eth->soc->offload_version;
	ppe->accounting = eth->soc->has_accounting;
	return ppe;
}

struct mtk_ppe *ppe_hw_at(struct mtk_eth *eth, unsigned int index, bool take)
{
	struct mtk_ppe *ppe = eth->ppe[index];

	if (take)
		eth->ppe[index] = NULL;
	return ppe;
}

struct ppe_layout ppe_hw_layout(struct mtk_ppe *ppe)
{
	const struct mtk_soc_data *soc = ppe->eth->soc;

	return (struct ppe_layout){ soc->foe_entry_size, soc->version,
		soc->hash_offset, ppe->accounting, IS_ENABLED(CONFIG_SOC_MT7621) };
}

int ppe_hw_l2_init(struct mtk_ppe *ppe)
{
	return rhashtable_init(&ppe->l2_flows, &mtk_flow_l2_ht_params);
}

void ppe_hw_l2_destroy(struct mtk_ppe *ppe)
{
	rhashtable_destroy(&ppe->l2_flows);
}

bool ppe_hw_alloc_dma(struct mtk_ppe *ppe, bool mib, size_t bytes)
{
	dma_addr_t *dma = mib ? &ppe->mib_phys : &ppe->foe_phys;
	void *cpu = dma_alloc_coherent(ppe->dev, bytes, dma, GFP_KERNEL);

	if (mib)
		ppe->mib_table = cpu;
	else
		ppe->foe_table = cpu;
	return cpu;
}

void ppe_hw_free_dma(struct mtk_ppe *ppe, bool mib, size_t bytes)
{
	if (mib) {
		if (ppe->mib_table)
			dma_free_coherent(ppe->dev, bytes, ppe->mib_table, ppe->mib_phys);
		ppe->mib_table = NULL;
	} else {
		if (ppe->foe_table)
			dma_free_coherent(ppe->dev, bytes, ppe->foe_table, ppe->foe_phys);
		ppe->foe_table = NULL;
	}
}

bool ppe_hw_alloc_sw(struct mtk_ppe *ppe, bool accounting, size_t count)
{
	if (accounting) {
		ppe->acct_table = kvcalloc(count, sizeof(struct mtk_foe_accounting), GFP_KERNEL);
		return ppe->acct_table;
	}
	ppe->foe_flow = kvcalloc(count, sizeof(*ppe->foe_flow), GFP_KERNEL);
	return ppe->foe_flow;
}

void ppe_hw_free_sw(struct mtk_ppe *ppe)
{
	kvfree(ppe->acct_table);
	kvfree(ppe->foe_flow);
	ppe->acct_table = NULL;
	ppe->foe_flow = NULL;
}

void ppe_hw_tables(struct mtk_ppe *ppe, struct ppe_tables *tables)
{
	*tables = (struct ppe_tables){ ppe->foe_table, ppe->foe_phys, ppe->mib_phys };
}

void ppe_hw_set_running(struct mtk_ppe *ppe, bool running)
{
	spin_lock_bh(&ppe->flow_lock);
	ppe->running = running;
	spin_unlock_bh(&ppe->flow_lock);
}

bool ppe_hw_active(struct mtk_ppe *ppe)
{
	return container_of(ppe, struct ppe_owner, ppe)->active;
}

void ppe_hw_set_active(struct mtk_ppe *ppe, bool active)
{
	container_of(ppe, struct ppe_owner, ppe)->active = active;
}

/* The closed flow gate has drained all clients of the serial port. */
bool ppe_hw_mib_pending(struct mtk_ppe *ppe)
{
	return container_of(ppe, struct ppe_owner, ppe)->pending;
}

void ppe_hw_quarantine(struct mtk_ppe *ppe)
{
	dev_err(ppe->dev, "PPE stop unconfirmed, retaining DMA tables\n");
}

void ppe_hw_sleep(unsigned long min, unsigned long max)
{
	usleep_range(min, max);
}

u32 ppe_hw_read(struct mtk_ppe *ppe, unsigned int reg)
{
	return readl(ppe->base + reg);
}

void ppe_hw_write(struct mtk_ppe *ppe, unsigned int reg, u32 val)
{
	writel(val, ppe->base + reg);
}

int ppe_hw_wait(struct mtk_ppe *ppe, unsigned int reg, u32 mask, bool atomic)
{
	u32 val;
	int ret;

	if (atomic)
		ret = readl_poll_timeout_atomic(ppe->base + reg, val, !(val & mask),
					       20, MTK_PPE_WAIT_TIMEOUT_US);
	else
		ret = readl_poll_timeout(ppe->base + reg, val, !(val & mask),
					20, MTK_PPE_WAIT_TIMEOUT_US);
	if (ret)
		dev_err(ppe->dev, "%s table busy", reg == MTK_PPE_MIB_SER_CR ? "MIB" : "PPE");
	return ret;
}

struct mtk_foe_accounting *ppe_hw_account(struct mtk_ppe *ppe, u16 index,
					  struct ppe_mib_state *state)
{
	struct mtk_foe_accounting *table = ppe->acct_table;

	lockdep_assert_held(&ppe->flow_lock);
	if (state) {
		state->version = ppe->eth->soc->version;
		state->pending = container_of(ppe, struct ppe_owner, ppe)->pending;
	}
	return table ? &table[index] : NULL;
}

void ppe_hw_pending(struct mtk_ppe *ppe, bool pending)
{
	lockdep_assert_held(&ppe->flow_lock);
	container_of(ppe, struct ppe_owner, ppe)->pending = pending;
}
