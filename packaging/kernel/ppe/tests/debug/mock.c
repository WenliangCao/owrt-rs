// SPDX-License-Identifier: GPL-2.0-only
/* QEMU-only. Both implementations see the same frozen synthetic DMA image.
 * The real seq_file proxy, read retries, formats and removal run in Linux.
 */
#include <linux/debugfs.h>
#include <linux/module.h>
#include <linux/vmalloc.h>
#include "mtk_eth_soc.h"
#include "ppe_rs/flows/bridge.h"

int original_init(struct mtk_ppe *ppe, int index);

/* Enough for all 4 KiB -> 8 MiB single_open retries and a seek. */
#define TRACE_SIZE (MTK_PPE_ENTRIES * 16)
static struct mtk_ppe original, candidate;
static struct mtk_soc_data soc;
static struct mtk_eth eth;
static struct dentry *control;
static u16 *trace;
static u32 reference_calls, rust_calls;
static void *table;
static bool live, compare;
static DEFINE_SPINLOCK(flow_lock);
static DECLARE_COMPLETION(entered);
static DECLARE_COMPLETION(resume_reader);
static atomic_t gate = ATOMIC_INIT(0);

void ppe_flows_lock(struct mtk_ppe *ppe)
{
	/* Park exactly one real show callback outside the spin lock while a
	 * second process removes its dentry. No timer-based ordering.
	 */
	if (atomic_cmpxchg(&gate, 1, 0) == 1) {
		complete(&entered);
		WARN_ON(!wait_for_completion_timeout(&resume_reader, 30 * HZ));
	}
	spin_lock_bh(&flow_lock);
}

bool ppe_flows_live(struct mtk_ppe *ppe)
{
	lockdep_assert_held(&flow_lock);
	return live;
}

void ppe_flows_unlock(struct mtk_ppe *ppe)
{
	spin_unlock_bh(&flow_lock);
}

struct mtk_foe_accounting *mtk_ppe_mib_entry_read(struct mtk_ppe *ppe, u16 index)
{
	static struct mtk_foe_accounting counters;
	u32 n;

	if (ppe == &candidate)
		lockdep_assert_held(&flow_lock);
	WARN_ON(!live);
	if (!compare)
		return NULL;
	if (ppe == &original) {
		n = reference_calls++;
		if (WARN_ON(n >= TRACE_SIZE))
			return NULL;
		trace[n] = index;
	} else {
		n = rust_calls++;
		if (WARN_ON(n >= reference_calls || n >= TRACE_SIZE || trace[n] != index))
			return NULL;
	}
	/* Change on each read, including retries. Exercise absent accounting,
	 * zeroes and unsigned values above the signed 64-bit limit.
	 */
	if (index % 7 == 3)
		return NULL;
	counters.bytes = U64_MAX - n;
	counters.packets = (u64)n << 41 | index;
	return &counters;
}

/* Called between reads by a single process with no view open. */
static void prepare(unsigned int scenario)
{
	static const unsigned int sizes[] = { 0, MTK_FOE_ENTRY_V1_SIZE,
		MTK_FOE_ENTRY_V2_SIZE, MTK_FOE_ENTRY_V3_SIZE };
	unsigned int version = scenario <= 3 ? scenario : 2;
	unsigned int count = version == 1 ? 32 : 128;
	unsigned int stride = sizes[version];
	unsigned int i, j;
	u32 seed = 0x1d92eab1;

	soc.version = version;
	soc.foe_entry_size = stride;
	original.foe_table = candidate.foe_table = table +
		MTK_PPE_ENTRIES * (MTK_FOE_ENTRY_V3_SIZE - stride);
	memset(original.foe_table, 0, MTK_PPE_ENTRIES * stride);
	if (scenario == 4)
		count = 0;
	if (scenario == 5)
		count = MTK_PPE_ENTRIES;
	for (i = 0; i < count; ++i) {
		u16 slot = i + 1 == count ? MTK_PPE_ENTRIES - 1 : i;
		u32 *w = (u32 *)mtk_foe_get_entry(&original, slot);
		u32 state = scenario == 5 ? 2 : (i + 2) & 3;
		u32 type = scenario == 5 ? i % 8 : i / 4;

		for (j = 0; j < stride / 4; j++) {
			seed = seed * 1664525 + 1013904223;
			w[j] = seed;
		}
		w[0] = (w[0] & 0xc07fffff) | state << 28 |
			type << (version == 1 ? 25 : 23);
	}
	live = compare = true;
	reference_calls = rust_calls = 0;
}

static int report_get(void *data, u64 *value)
{
	if (reference_calls != rust_calls)
		return -EINVAL;
	*value = reference_calls;
	return 0;
}

static int scenario_set(void *data, u64 value)
{
	switch (value) {
	case 1 ... 5:
		prepare(value);
		break;
	case 6:
		live = false;
		break;
	case 7:
		compare = false;
		live = true;
		atomic_set(&gate, 1);
		break;
	case 8:
		return wait_for_completion_timeout(&entered, 30 * HZ) ? 0 : -ETIMEDOUT;
	case 9:
		mtk_ppe_debugfs_remove(&candidate);
		break;
	case 10:
		complete(&resume_reader);
		break;
	case 11:
		return mtk_ppe_debugfs_init(&candidate, 1);
	default:
		return -EINVAL;
	}
	return 0;
}
DEFINE_DEBUGFS_ATTRIBUTE(scenario_ops, report_get, scenario_set, "%llu\n");

static int __init debug_test_init(void)
{
	table = vzalloc(MTK_PPE_ENTRIES * MTK_FOE_ENTRY_V3_SIZE);
	trace = vzalloc(array_size(TRACE_SIZE, sizeof(*trace)));
	if (!table || !trace) {
		vfree(trace);
		vfree(table);
		return -ENOMEM;
	}
	eth.soc = &soc;
	candidate.eth = original.eth = &eth;
	prepare(1);
	original_init(&original, 0);
	mtk_ppe_debugfs_init(&candidate, 1);
	control = debugfs_create_file_unsafe("scenario", 0600, NULL, NULL, &scenario_ops);
	return 0;
}

static void __exit debug_test_exit(void)
{
	debugfs_remove(control);
	mtk_ppe_debugfs_remove(&candidate);
	debugfs_lookup_and_remove("ppe0", NULL);
	vfree(trace);
	vfree(table);
}
module_init(debug_test_init);
module_exit(debug_test_exit);
MODULE_LICENSE("GPL");
