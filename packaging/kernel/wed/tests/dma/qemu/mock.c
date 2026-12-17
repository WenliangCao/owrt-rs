// SPDX-License-Identifier: GPL-2.0-only
/* Only for the isolated ARM64 virt test kernel. Real DMA API and page
 * allocator, no hardware DMA, fake MMIO and mt76 callbacks.
 */
#include <linux/debug_locks.h>
#include <linux/dma-mapping.h>
#include <linux/mm.h>
#include <linux/module.h>
#include <linux/of_address.h>
#include <linux/of_reserved_mem.h>
#include <linux/slab.h>
#include "mtk_wed.h"

#if !defined(CONFIG_DMA_API_DEBUG) || !defined(CONFIG_DEBUG_VM) || \
	!defined(CONFIG_DEBUG_PAGEALLOC_ENABLE_DEFAULT) || !defined(CONFIG_PROVE_LOCKING)
#error Run in the tests/qemu/kernel.sh guest
#endif

MODULE_LICENSE("GPL");
MODULE_DESCRIPTION("WED Rust DMA allocator lifetime checks");
static bool coherent;
static unsigned int version;
module_param(coherent, bool, 0);
module_param(version, uint, 0);

static unsigned int fail_alloc, fail_map, acquired, released;
static unsigned int tokens, callbacks;
static struct mtk_wed_hw hw;
static struct mtk_wed_device dev;
static struct mtk_wed_soc_data soc;
static u32 window[4];

/* Interpose only on order-0 pages, with successful requests going directly
 * to Linux. No page metadata is set up or repaired by the fixture.
 */
static struct page *take_page(gfp_t flags)
{
	struct page *page;

	if (acquired + 1 == fail_alloc)
		return NULL;
	page = alloc_page(flags);
	if (page)
		acquired++;
	return page;
}

static dma_addr_t map_page(struct device *d, struct page *page, size_t offset,
			   size_t len, enum dma_data_direction dir)
{
	if (acquired == fail_map)
		return DMA_MAPPING_ERROR;
	return dma_map_page(d, page, offset, len, dir);
}

static void put_back(struct page *page)
{
	WARN_ON(page_count(page) != 1 || page_private(page) || PageLRU(page));
	released++;
	__free_page(page);
}

#undef alloc_page
#undef __free_page
#undef dma_map_page
#define alloc_page take_page
#define __free_page put_back
#define dma_map_page map_page
#include "wed_rs/dma/bridge.c"

#include "fixture.h"

u32 fixture_version(struct mtk_wed_device *d) { return d->version; }
bool fixture_hw_rro(struct mtk_wed_device *d) { return d->wlan.hw_rro; }
u32 fixture_nrx(void) { return 1536; }
void record(u32 space, u32 offset, u32 value) { }

/* The disposable guest sets panic_on_warn and rejects every warning. */
#define CHECK(test) WARN_ON_ONCE(!(test))

static int run(enum task op, u32 index)
{
	return exercise(&dev, op, index, (void __iomem *)window, false);
}

static u32 init_tx(void *p, dma_addr_t addr, int token)
{
	struct page *page = virt_to_page(p);

	WARN_ON(page_private(page) + offset_in_page(p) != addr);
	WARN_ON(token != dev.wlan.token_start + callbacks);
	callbacks++;
	memset(p, 0x36, 76);
	return 76;
}

static u32 init_rx(struct mtk_wed_device *d, int count)
{
	WARN_ON(tokens || !d->rx_buf_ring.desc || count != d->wlan.rx_npkt);
	tokens = count;
	return 0;
}

static void release_rx(struct mtk_wed_device *d)
{
	WARN_ON(tokens != d->wlan.rx_npkt || !d->rx_buf_ring.desc);
	tokens = 0;
}

static int faults(void)
{
	unsigned int count = version == 3 ? 256 : 2048;
	unsigned int positions[] = {1, count / 2, count};
	int i, j;

	for (i = 0; i < ARRAY_SIZE(positions); i++) {
		for (j = 0; j < 2; j++) {
			acquired = released = callbacks = 0;
			fail_alloc = j ? 0 : positions[i];
			fail_map = j ? positions[i] : 0;
			CHECK(run(version == 3 ? RX_POOL : TX_POOL, 0) == -ENOMEM);
			CHECK(!tokens && acquired == positions[i] - 1 + j);
			CHECK(acquired == released);
			CHECK(!dev.tx_buf_ring.first && !dev.hw_rro.first);
			CHECK(!dev.tx_buf_ring.desc && !dev.rx_buf_ring.desc && !dev.hw_rro.desc);
		}
	}
	fail_alloc = fail_map = 0;
	return 0;
}

static int chain(struct page *page, __le32 *desc, u32 count, u32 stride)
{
	while (count) {
		count--;
		CHECK(page && !PageTail(page) && !PageLRU(page) && !PagePrivate(page));
		CHECK(page_count(page) == 1 && !page->mapping);
		CHECK(page_private(page) == le32_to_cpu(desc[count * stride]));
		page = page->lru.prev ? list_entry(page->lru.prev, struct page, lru) : NULL;
	}
	CHECK(!page);
	return 0;
}

static int allocate(void)
{
	int i;

	callbacks = acquired = released = 0;
	CHECK(!run(TX_POOL, 0) && !run(AMSDU_POOL, 0));
	CHECK(callbacks == (version == 3 ? 0 : 4096));
	CHECK(acquired == (version == 3 ? 16384 : 2048));
	CHECK(!chain(dev.tx_buf_ring.first, (__le32 *)dev.tx_buf_ring.desc,
		     acquired, version == 3 ? 4 : 8));
	for (i = 0; i < 2; i++) {
		CHECK(!run(TX_SETUP, i));
		CHECK(!run(RX_SETUP, i));
	}
	CHECK(!run(RX_POOL, 0) && tokens == dev.wlan.rx_npkt);
	if (version == 3)
		CHECK(!chain(dev.hw_rro.first, (__le32 *)dev.hw_rro.desc, 256, 64));
	/* A device may have overwritten every coherent descriptor. Reclamation
	 * must only use the CPU's own page metadata and mapping records.
	 */
	memset(dev.tx_buf_ring.desc, 0xff, dev.tx_buf_ring.size * soc.tx_ring_desc_size);
	if (version == 3)
		memset(dev.hw_rro.desc, 0xff, dev.hw_rro.size * sizeof(*dev.hw_rro.desc));
	return 0;
}

static int control(const char *value, const struct kernel_param *kp)
{
	if (!debug_locks || !hw.dev)
		return -EINVAL;
	if (sysfs_streq(value, "faults"))
		return faults();
	if (sysfs_streq(value, "allocate"))
		return allocate();
	if (sysfs_streq(value, "reset")) {
		CHECK(!run(RESET, 0) && !run(DROP_RX, 0) && !run(DROP_RX, 0));
		CHECK(!tokens && released == (version == 3 ? 256 : 0));
	} else if (sysfs_streq(value, "detach")) {
		CHECK(!run(DROP_ALL, 0) && !run(DROP_ALL, 0));
		CHECK(acquired == released && !tokens);
	} else {
		return -EINVAL;
	}
	return 0;
}

static const struct kernel_param_ops control_ops = { .set = control };
module_param_cb(action, &control_ops, NULL, 0200);

static int __init install(void)
{
	int ret;

	if (version != 2 && version != 3)
		return -EINVAL;
	hw.dev = root_device_register("wed-dma");
	if (IS_ERR(hw.dev))
		return PTR_ERR(hw.dev);
	hw.dev->dma_coherent = coherent;
	ret = dma_coerce_mask_and_coherent(hw.dev, DMA_BIT_MASK(32));
	if (ret) {
		root_device_unregister(hw.dev);
		return ret;
	}
	dev.hw = &hw;
	hw.soc = &soc;
	dev.version = hw.version = version;
	soc.tx_ring_desc_size = version == 3 ? 8 : 16;
	dev.wlan.nbuf = dev.wlan.token_start = version == 3 ? 8192 : 4096;
	dev.wlan.rx_nbuf = 65536;
	dev.wlan.rx_npkt = version == 3 ? 24576 : 12288;
	dev.wlan.rx_size = SKB_WITH_OVERHEAD(2048);
	dev.wlan.hw_rro = version == 3;
	dev.wlan.init_buf = init_tx;
	dev.wlan.init_rx_buf = init_rx;
	dev.wlan.release_rx_buf = release_rx;
	return 0;
}

static void __exit uninstall(void)
{
	WARN_ON(acquired != released || tokens || !debug_locks);
	root_device_unregister(hw.dev);
}
module_init(install);
module_exit(uninstall);
