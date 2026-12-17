// SPDX-License-Identifier: GPL-2.0-only
/* Linux full-proxy debugfs callbacks and DMA accessors. */
#include <linux/debugfs.h>
#include <linux/seq_file.h>
#include "../../mtk_eth_soc.h"
#include "../flows/bridge.h"

#ifdef CONFIG_DEBUG_FS
static_assert(MTK_PPE_ENTRIES == 16384);
static_assert(MTK_FOE_ENTRY_V1_SIZE == 80);
static_assert(offsetof(struct mtk_foe_entry, ipv4.l2) == 11 * sizeof(u32));
static_assert(offsetof(struct mtk_foe_entry, ipv6.l2) == 15 * sizeof(u32));
static_assert(sizeof(struct mtk_foe_accounting) == 2 * sizeof(u64));

int ppe_debug_show(struct seq_file *seq, struct mtk_ppe *ppe, u8 version, bool bind);
u32 ppe_debug_lock(struct mtk_ppe *ppe, u16 index);
void ppe_debug_read(struct mtk_ppe *ppe, u16 index, u32 *words, struct mtk_foe_accounting *totals);
bool ppe_debug_full(struct seq_file *seq);

u32 ppe_debug_lock(struct mtk_ppe *ppe, u16 index)
{
	ppe_flows_lock(ppe);
	if (!ppe_flows_live(ppe))
		return 0;
	return READ_ONCE(mtk_foe_get_entry(ppe, index)->ib1);
}

/* The caller holds the flow lock across the MIB transaction and snapshot. */
void ppe_debug_read(struct mtk_ppe *ppe, u16 index, u32 *words, struct mtk_foe_accounting *totals)
{
	struct mtk_foe_accounting *acct = mtk_ppe_mib_entry_read(ppe, index);

	if (!words)
		return;
	*totals = acct ? *acct : (struct mtk_foe_accounting){};
	dma_rmb();
	memcpy(words + 1, mtk_foe_get_entry(ppe, index)->data,
	       MTK_FOE_ENTRY_V1_SIZE - sizeof(u32));
}

bool ppe_debug_full(struct seq_file *seq)
{
	return seq_has_overflowed(seq);
}

static int entries_show(struct seq_file *seq, void *unused)
{
	struct mtk_ppe *ppe = seq->private;

	return ppe_debug_show(seq, ppe, ppe->eth->soc->version, false);
}
DEFINE_SHOW_ATTRIBUTE(entries);

static int bind_show(struct seq_file *seq, void *unused)
{
	struct mtk_ppe *ppe = seq->private;

	return ppe_debug_show(seq, ppe, ppe->eth->soc->version, true);
}
DEFINE_SHOW_ATTRIBUTE(bind);
#endif

int mtk_ppe_debugfs_init(struct mtk_ppe *ppe, int index)
{
#ifdef CONFIG_DEBUG_FS
	snprintf(ppe->dirname, sizeof(ppe->dirname), "ppe%d", index);
	ppe->debugfs = debugfs_create_dir(ppe->dirname, NULL);
	debugfs_create_file("entries", 0444, ppe->debugfs, ppe, &entries_fops);
	debugfs_create_file("bind", 0444, ppe->debugfs, ppe, &bind_fops);
#endif
	return 0;
}

void mtk_ppe_debugfs_remove(struct mtk_ppe *ppe)
{
#ifdef CONFIG_DEBUG_FS
	/* Wait for in-flight read/seek callbacks before disabling MMIO. */
	debugfs_remove(ppe->debugfs);
	ppe->debugfs = NULL;
#endif
}
