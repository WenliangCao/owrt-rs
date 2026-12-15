// SPDX-License-Identifier: GPL-2.0-only
/* Test-only module for the ARM64 virt guest. No physical device or DMA. */
#include <linux/completion.h>
#include <linux/debug_locks.h>
#include <linux/iopoll.h>
#include <linux/module.h>
#include <linux/mutex.h>
#include "mtk_wed.h"
#include "wed_rs/bridge.h"
#include "wed_rs/wo/bridge.h"

#ifndef CONFIG_PROVE_LOCKING
#error Run this fixture with CONFIG_PROVE_LOCKING
#endif

MODULE_LICENSE("GPL");
MODULE_DESCRIPTION("WED debugfs differential, memory-backed Linux register map");
static unsigned int version;
module_param(version, uint, 0);

static DEFINE_MUTEX(hw_lock);
u32 wed_wo_tx_count(struct mtk_wed_hw *hw) { lockdep_assert_held(&hw_lock); return 5; }
u32 wed_wo_tx_peak(struct mtk_wed_hw *hw) { lockdep_assert_held(&hw_lock); return 21; }
static DECLARE_COMPLETION(in_read);
static DECLARE_COMPLETION(resume_read);
static bool pause_read, fail_read;
static struct dentry *removing;
static bool drained;
static u32 wed[0x2000 / 4], wdma[0x208 / 4], wifi[4][4];
static struct mtk_wed_soc_data soc;
static struct mtk_wed_hw hw[2];
static struct mtk_wed_device dev[2];

void original_add_debugfs(struct mtk_wed_hw *h);
void wed_rs_hw_lock(void) { mutex_lock(&hw_lock); }
void wed_rs_hw_unlock(void) { mutex_unlock(&hw_lock); }

struct mtk_wed_device *wed_linux_attached(int index)
{
	lockdep_assert_held(&hw_lock);
	return index == 1 ? hw[index].wed_dev : NULL;
}

static int mem_read(void *context, unsigned int reg, unsigned int *value)
{
	struct dentry *pending = xchg(&removing, NULL);

	if (pending) {
		int unlinked, ret;

		complete(&in_read);
		/* Removal must unlink first and then wait for this callback.
		 * The lookup reference keeps the dentry alive during the check.
		 */
		ret = read_poll_timeout(d_unlinked, unlinked, unlinked, 1000,
					5000000, false, pending);
		dput(pending);
		if (ret)
			return ret;
		WRITE_ONCE(drained, true);
	}
	if (READ_ONCE(pause_read)) {
		WRITE_ONCE(pause_read, false);
		complete(&in_read);
		if (!wait_for_completion_timeout(&resume_read, 5 * HZ))
			return -ETIMEDOUT;
	}
	if (READ_ONCE(fail_read))
		return -EIO;
	*value = wed[reg / 4];
	return 0;
}

static int mem_write(void *context, unsigned int reg, unsigned int value)
{
	wed[reg / 4] = value;
	return 0;
}

static const struct regmap_config config = {
	.name = "wed_fixture",
	.reg_bits = 32,
	.reg_stride = 4,
	.val_bits = 32,
	.max_register = sizeof(wed) - 4,
	.reg_read = mem_read,
	.reg_write = mem_write,
};

static void teardown(void)
{
	int i;

	/* Removal drains active debugfs operations outside hw_lock. */
	for (i = 0; i < ARRAY_SIZE(hw); i++) {
		debugfs_remove(hw[i].debugfs_dir);
		hw[i].debugfs_dir = NULL;
	}
}

static int control(const char *value, const struct kernel_param *kp)
{
	if (!debug_locks || !hw[1].debugfs_dir)
		return -EINVAL;
	if (sysfs_streq(value, "fail")) {
		WRITE_ONCE(fail_read, true);
	} else if (sysfs_streq(value, "resume")) {
		WRITE_ONCE(fail_read, false);
	} else if (sysfs_streq(value, "pause")) {
		WRITE_ONCE(pause_read, true);
	} else if (sysfs_streq(value, "detach")) {
		if (!wait_for_completion_timeout(&in_read, 5 * HZ))
			return -ETIMEDOUT;
		if (mutex_trylock(&hw_lock)) {
			mutex_unlock(&hw_lock);
			complete(&resume_read);
			return -EINVAL;
		}
		complete(&resume_read);
		mutex_lock(&hw_lock);
		hw[1].wed_dev = NULL;
		mutex_unlock(&hw_lock);
	} else if (sysfs_streq(value, "reattach")) {
		mutex_lock(&hw_lock);
		hw[1].wed_dev = &dev[1];
		removing = debugfs_lookup("txinfo", hw[1].debugfs_dir);
		mutex_unlock(&hw_lock);
		if (!removing)
			return -ENOENT;
	} else if (sysfs_streq(value, "remove")) {
		if (!wait_for_completion_timeout(&in_read, 5 * HZ))
			return -ETIMEDOUT;
		teardown();
		if (!READ_ONCE(drained))
			return -EINVAL;
	} else {
		return -EINVAL;
	}
	return debug_locks ? 0 : -EINVAL;
}
static const struct kernel_param_ops control_ops = { .set = control };
module_param_cb(action, &control_ops, NULL, 0200);

static int __init install(void)
{
	struct regmap *map;
	int i, q;

	if (version < 1 || version > 3 || !debug_locks)
		return -EINVAL;
	map = regmap_init(NULL, NULL, NULL, &config);
	if (IS_ERR(map))
		return PTR_ERR(map);
	soc.tx_ring_desc_size = version == 3 ? 8 : 16;
	for (i = 0; i < ARRAY_SIZE(wed); i++)
		wed[i] = 0xc0000000 | (i << 2);
	for (i = 0; i < ARRAY_SIZE(wdma); i++)
		wdma[i] = 0xd0000000 | (i << 2);
	for (i = 0; i < ARRAY_SIZE(wifi); i++)
		for (q = 0; q < ARRAY_SIZE(wifi[i]); q++)
			wifi[i][q] = 0xa0000000 | (i << 16) | (q << 2);
	for (i = 0; i < ARRAY_SIZE(hw); i++) {
		hw[i].version = version;
		hw[i].index = i;
		hw[i].soc = &soc;
		hw[i].regs = map;
		hw[i].wdma = (void __iomem *)wdma;
		hw[i].wed_dev = &dev[i];
		dev[i].hw = &hw[i];
		dev[i].running = true;
		dev[i].tx_buf_ring.size = version == 3 ? 65536 : 4096;
		dev[i].rx_buf_ring.size = version == 1 ? 0 : 65536;
		dev[i].hw_rro.size = version == 3 ? 65536 : 0;
		for (q = 0; q < 2; q++) {
			dev[i].tx_ring[q].wpdma = (void __iomem *)wifi[q];
			dev[i].rx_ring[q].wpdma = (void __iomem *)wifi[q + 2];
		}
	}
	mutex_lock(&hw_lock);
	original_add_debugfs(&hw[0]);
	mtk_wed_hw_add_debugfs(&hw[1]);
	mutex_unlock(&hw_lock);
	return 0;
}

static void __exit uninstall(void)
{
	teardown();
	dput(removing);
	regmap_exit(hw[0].regs);
}
module_init(install);
module_exit(uninstall);
