// SPDX-License-Identifier: GPL-2.0-only
/* Simulated register window, real lockdep, rhashtable, DMA API and devres. */
#include <linux/dma-mapping.h>
#include <linux/kthread.h>
#include <linux/module.h>
#include <linux/rcupdate.h>
#include "ppe_rs/hw/bridge.h"
#include "mtk_ppe_regs.h"

static const struct mtk_soc_data soc = {
	.version = 2, .offload_version = 2, .hash_offset = 4,
	.foe_entry_size = MTK_FOE_ENTRY_V2_SIZE, .ppe_num = 2, .has_accounting = true,
};
static struct mtk_eth eth;
static u32 mmio[2][256] __aligned(64);
static unsigned int debug_count;

int mtk_ppe_debugfs_init(struct mtk_ppe *ppe, int index)
{
	debug_count++;
	return 0;
}

void mtk_ppe_debugfs_remove(struct mtk_ppe *ppe)
{
	debug_count--;
}

/* CPU 1 supplies register completions. Keep the guest's real poll primitives. */
static int complete_reads(void *data)
{
	struct mtk_ppe *ppe = data;
	void __iomem *command = ppe->base + MTK_PPE_MIB_SER_CR;

	while (!kthread_should_stop()) {
		u32 value = readl(command);

		if (value & MTK_PPE_MIB_SER_CR_ST) {
			writel(value & MTK_PPE_MIB_SER_CR_ADDR, ppe->base + MTK_PPE_MIB_SER_R0);
			writel(1 << 16, ppe->base + MTK_PPE_MIB_SER_R1);
			writel(0, ppe->base + MTK_PPE_MIB_SER_R2);
			writel(0, command);
		}
		cond_resched();
	}
	return 0;
}

#define require(expr) do { if (!(expr)) { pr_err("PPE-HW-FAIL line=%d\n", __LINE__); goto fail; } } while (0)

static int exercise(void)
{
	struct task_struct *worker = NULL;
	struct mtk_ppe *ppe;
	int i, ret = -EIO;

	for (i = 0; i < ARRAY_SIZE(mmio); i++) {
		ppe = mtk_ppe_init(&eth, (void __iomem *)mmio[i], i);
		require(ppe);
		eth.ppe[i] = ppe;
		require(!ppe->running && ppe->foe_table && ppe->mib_table);
	}
	require(!ppe_hw_ready(&eth) && debug_count == ARRAY_SIZE(mmio));
	for (i = 0; i < ARRAY_SIZE(mmio); i++) {
		ppe = eth.ppe[i];
		mtk_ppe_start(ppe);
		mtk_ppe_update_mtu(ppe, 1500);
		require(ppe->running && ppe_hw_active(ppe));
		require(readl(ppe->base + MTK_PPE_TB_BASE) == ppe->foe_phys);
		require(readl(ppe->base + MTK_PPE_MIB_TB_BASE) == ppe->mib_phys);
		require(readl(ppe->base + MTK_PPE_VLAN_MTU1) == (1526U << 16 | 1522));
	}
	ppe = eth.ppe[0];
	worker = kthread_create(complete_reads, ppe, "ppe-complete");
	require(!IS_ERR(worker));
	kthread_bind(worker, 1);
	wake_up_process(worker);
	for (i = 0; i < 256; i++) {
		struct mtk_foe_accounting *acct;
		u16 slot = (i * 8191) & MTK_PPE_HASH_MASK;
		bool ok;

		spin_lock_bh(&ppe->flow_lock);
		acct = mtk_ppe_mib_entry_read(ppe, slot);
		ok = acct && acct->packets == 1 && acct->bytes == slot;
		spin_unlock_bh(&ppe->flow_lock);
		require(ok);
	}
	kthread_stop(worker);
	worker = NULL;
	require(!mtk_ppe_prepare_reset(ppe) && !ppe->running);
	require(eth.ppe[1]->running);
	writel(MTK_PPE_GLO_CFG_BUSY | MTK_PPE_GLO_CFG_EN, ppe->base + MTK_PPE_GLO_CFG);
	require(mtk_ppe_stop(ppe) == -ETIMEDOUT && ppe_hw_active(ppe));
	require(!mtk_ppe_stop(eth.ppe[1]));
	writel(MTK_PPE_GLO_CFG_EN, ppe->base + MTK_PPE_GLO_CFG);
	require(!ppe_hw_ready(&eth));
	require(!ppe_hw_active(ppe));
	mtk_ppe_start(ppe);
	require(ppe->running);
	ret = 0;
fail:
	if (!IS_ERR_OR_NULL(worker))
		kthread_stop(worker);
	mtk_ppe_deinit(&eth);
	mtk_ppe_deinit(&eth);
	return debug_count || eth.ppe[0] || eth.ppe[1] ? -EIO : ret;
}

static int __init lifecycle_init(void)
{
	int ret;

	if (!cpu_online(1) || set_cpus_allowed_ptr(current, cpumask_of(0)))
		return -ENODEV;
	eth.dev = root_device_register("ppe-lifecycle");
	if (IS_ERR(eth.dev))
		return PTR_ERR(eth.dev);
	eth.soc = &soc;
	eth.dev->dma_mask = &eth.dev->coherent_dma_mask;
	ret = dma_set_mask_and_coherent(eth.dev, DMA_BIT_MASK(32));
	if (!ret)
		ret = exercise();
	root_device_unregister(eth.dev);
	rcu_barrier();
	if (!ret)
		pr_info("PPE-HW loaded 2 engines, completed 256 reads, retried stop and released DMA\n");
	return ret;
}

static void __exit lifecycle_exit(void) {}
module_init(lifecycle_init);
module_exit(lifecycle_exit);
MODULE_LICENSE("GPL");
MODULE_DESCRIPTION("Isolated PPE hardware lifecycle test");
