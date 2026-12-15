// SPDX-License-Identifier: GPL-2.0-only
/* Linux layout, callbacks, locking and DMA operations for the WO processor. */
#include <linux/completion.h>
#include <linux/dma-mapping.h>
#include <linux/firmware.h>
#include <linux/interrupt.h>
#include <linux/mfd/syscon.h>
#include <linux/mm.h>
#include <linux/of_address.h>
#include <linux/of_irq.h>
#include <linux/of_reserved_mem.h>
#include "../../mtk_wed.h"
#include "../../mtk_wed_wo.h"
#include "bridge.h"

static_assert(sizeof(dma_addr_t) == sizeof(u64));
static_assert(MTK_WED_WO_RING_SIZE == 256 && MTK_WED_WO_CMD_LEN == 1504);
static_assert(sizeof(struct mtk_wed_wo_queue_desc) == 32);
static_assert(sizeof(struct mtk_wed_mcu_hdr) == 32);
static_assert(sizeof(struct mtk_wed_wo_rx_stats) == 20);
static_assert(sizeof(struct mtk_wed_fw_trailer) == 36);
static_assert(sizeof(struct mtk_wed_fw_region) == 40);
static_assert(MTK_WED_WO_CMD_RXCNT_INFO == 22);
static_assert(sizeof(struct wo_region) == 8);

#define RING_BYTES (MTK_WED_WO_RING_SIZE * sizeof(struct mtk_wed_wo_queue_desc))
/* Streaming mappings never share a cache line with another DMA owner. */
#define FRAG_BYTES ALIGN(MTK_WED_WO_CMD_LEN, ARCH_DMA_MINALIGN)

struct wo_linux {
	struct mtk_wed_hw *hw;
	struct mtk_wed_wo *wo;
	struct regmap *ccif, *boot;
	struct tasklet_struct tasklet;
	struct mutex tx;
	spinlock_t reply;
	struct completion done;
	unsigned int irq;
};

void *wed_wo_zalloc(size_t size)
{
	return kzalloc(size, GFP_KERNEL);
}

void wed_wo_free(void *ptr)
{
	kfree(ptr);
}

static void wo_tasklet(struct tasklet_struct *t)
{
	struct wo_linux *c = from_tasklet(c, t, tasklet);

	wed_wo_tasklet(c->wo);
}

static irqreturn_t wo_irq(int irq, void *opaque)
{
	struct wo_linux *c = opaque;

	wed_wo_irq(c->wo);
	return IRQ_HANDLED;
}

struct wo_linux *wed_wo_context(struct mtk_wed_hw *hw, struct mtk_wed_wo *wo)
{
	struct wo_linux *c = kzalloc(sizeof(*c), GFP_KERNEL);

	if (!c)
		return NULL;
	c->hw = hw;
	c->wo = wo;
	mutex_init(&c->tx);
	spin_lock_init(&c->reply);
	init_completion(&c->done);
	tasklet_setup(&c->tasklet, wo_tasklet);
	return c;
}

void wed_wo_publish(struct mtk_wed_hw *hw, struct mtk_wed_wo *wo)
{
	WRITE_ONCE(hw->wed_wo, wo);
}

struct mtk_wed_wo *wed_wo_current(struct mtk_wed_hw *hw)
{
	return READ_ONCE(hw->wed_wo);
}

bool wed_wo_rx_capable(struct mtk_wed_device *dev)
{
	return mtk_wed_get_rx_capa(dev);
}

struct mtk_wed_wo *wed_wo_get(struct mtk_wed_device *dev)
{
	return READ_ONCE(dev->hw->wed_wo);
}

int wed_wo_regs(struct wo_linux *c)
{
	struct device_node *node = c->hw->node;
	struct device_node *np;

	c->boot = syscon_regmap_lookup_by_phandle(node, "mediatek,wo-cpuboot");
	if (IS_ERR(c->boot))
		return PTR_ERR(c->boot);
	np = of_parse_phandle(node, "mediatek,wo-ccif", 0);
	if (!np)
		return -ENODEV;
	c->ccif = syscon_regmap_lookup_by_phandle(np, NULL);
	if (!IS_ERR(c->ccif))
		c->irq = irq_of_parse_and_map(np, 0);
	of_node_put(np);
	if (IS_ERR(c->ccif))
		return PTR_ERR(c->ccif);
	return c->irq ? 0 : -ENODEV;
}

int wed_wo_irq_request(struct wo_linux *c)
{
	return request_irq(c->irq, wo_irq, IRQF_TRIGGER_HIGH, KBUILD_MODNAME, c);
}

void wed_wo_irq_release(struct wo_linux *c)
{
	free_irq(c->irq, c);
	tasklet_kill(&c->tasklet);
}

void wed_wo_schedule(struct wo_linux *c)
{
	tasklet_schedule(&c->tasklet);
}

int wed_wo_read(struct wo_linux *c, bool boot, u32 reg, u32 *val)
{
	return regmap_read(boot ? c->boot : c->ccif, reg, val);
}

int wed_wo_write(struct wo_linux *c, bool boot, u32 reg, u32 val)
{
	return regmap_write(boot ? c->boot : c->ccif, reg, val);
}

void wed_wo_wmb(void) { wmb(); }
void wed_wo_rmb(void) { dma_rmb(); }

void *wed_wo_coherent(struct wo_linux *c, u64 *addr)
{
	return dma_alloc_coherent(c->hw->dev, RING_BYTES, addr, GFP_KERNEL);
}

void wed_wo_free_coherent(struct wo_linux *c, void *ptr, u64 addr)
{
	dma_free_coherent(c->hw->dev, RING_BYTES, ptr, addr);
}

/* Rust advances by this exact stride and requests a large allocation only
 * with room for at least sixteen 1,536-byte frames in the queue. */
static_assert(FRAG_BYTES == 1536);
static_assert(PAGE_SIZE / FRAG_BYTES >= 2 && PAGE_SIZE / FRAG_BYTES <= 255);

u8 *wed_wo_page(bool large, u8 *slots)
{
	gfp_t gfp = GFP_KERNEL | GFP_DMA32 | __GFP_ZERO;
	struct page *page = NULL;

	/* Match Linux's page fragment allocator: speculative high order,
	 * no direct reclaim or emergency reserves, then a single base page. */
	if (large && PAGE_SIZE < 32768)
		page = alloc_pages((gfp & ~__GFP_DIRECT_RECLAIM) | __GFP_COMP |
				   __GFP_NOWARN | __GFP_NORETRY | __GFP_NOMEMALLOC,
				   get_order(32768));
	if (!page)
		page = alloc_pages(gfp, 0);
	if (!page)
		return NULL;
	*slots = page_size(page) / FRAG_BYTES;
	return page_address(page);
}

void wed_wo_put(const u8 *ptr)
{
	put_page(virt_to_head_page(ptr));
}

bool wed_wo_same_page(const u8 *a, const u8 *b)
{
	return a && b && virt_to_head_page(a) == virt_to_head_page(b);
}

int wed_wo_map(struct wo_linux *c, bool rx, u8 *ptr, u64 *addr)
{
	struct device *dev = c->hw->dev;

	*addr = dma_map_single(dev, ptr, FRAG_BYTES,
			       rx ? DMA_FROM_DEVICE : DMA_TO_DEVICE);
	if (dma_mapping_error(dev, *addr))
		return -ENOMEM;
	get_page(virt_to_head_page(ptr));
	return 0;
}

void wed_wo_unmap(struct wo_linux *c, bool rx, u8 *ptr, u64 addr)
{
	dma_unmap_single(c->hw->dev, addr, FRAG_BYTES,
			 rx ? DMA_FROM_DEVICE : DMA_TO_DEVICE);
	wed_wo_put(ptr);
}

void wed_wo_sync(struct wo_linux *c, bool rx, u64 addr, bool cpu)
{
	enum dma_data_direction dir = rx ? DMA_FROM_DEVICE : DMA_TO_DEVICE;

	if (cpu)
		dma_sync_single_for_cpu(c->hw->dev, addr, FRAG_BYTES, dir);
	else
		dma_sync_single_for_device(c->hw->dev, addr, FRAG_BYTES, dir);
}

void wed_wo_tx_lock(struct wo_linux *c) { mutex_lock(&c->tx); }
void wed_wo_tx_unlock(struct wo_linux *c) { mutex_unlock(&c->tx); }
void wed_wo_reply_lock(struct wo_linux *c) { spin_lock_bh(&c->reply); }
void wed_wo_reply_unlock(struct wo_linux *c) { spin_unlock_bh(&c->reply); }
void wed_wo_reinit(struct wo_linux *c) { reinit_completion(&c->done); }
void wed_wo_complete(struct wo_linux *c) { complete(&c->done); }

bool wed_wo_wait(struct wo_linux *c, u32 seconds)
{
	return wait_for_completion_timeout(&c->done, seconds * HZ) != 0;
}

void wed_wo_timeout(struct wo_linux *c, int cmd, u16 seq)
{
	dev_err(c->hw->dev, "Message %08x (seq %d) timeout\n", cmd, seq);
}

void wed_wo_stats(struct wo_linux *c, const u8 *bytes)
{
	struct mtk_wed_device *dev = c->hw->wed_dev;
	struct mtk_wed_wo_rx_stats stats;

	if (dev && dev->wlan.update_wo_rx_stats) {
		memcpy(&stats, bytes, sizeof(stats));
		dev->wlan.update_wo_rx_stats(dev, &stats);
	}
}

void wed_wo_log(struct wo_linux *c, const u8 *bytes, int len)
{
	dev_notice(c->hw->dev, "%.*s\n", len, bytes);
}

void wed_wo_profile(struct wo_linux *c, u32 sn, u32 total, u32 rro, u32 mod)
{
	dev_notice(c->hw->dev, "SN:%u latency: total=%u, rro:%u, mod:%u\n",
		   sn, total, rro, mod);
}

void wed_wo_target(struct wo_linux *c, u32 *version, u32 *index, bool *mt7981)
{
	*version = c->hw->version;
	*index = c->hw->index;
	*mt7981 = of_device_is_compatible(c->hw->node, "mediatek,mt7981-wed");
}

int wed_wo_region(struct wo_linux *c, const char *name, bool reserved,
		  struct wo_region *out)
{
	struct device_node *node = c->hw->node;
	struct device_node *np;
	struct reserved_mem *mem;
	struct resource res;
	u64 start, size;
	int ret;

	if (reserved) {
		ret = of_property_match_string(node, "memory-region-names", name);
		if (ret < 0)
			return ret;
		np = of_parse_phandle(node, "memory-region", ret);
	} else {
		np = of_parse_phandle(node, name, 0);
	}
	if (!np)
		return -ENODEV;
	if (reserved) {
		mem = of_reserved_mem_lookup(np);
		of_node_put(np);
		if (!mem)
			return -ENODEV;
		start = mem->base;
		size = mem->size;
	} else {
		ret = of_address_to_resource(np, 0, &res);
		of_node_put(np);
		if (ret < 0)
			return ret;
		start = res.start;
		size = resource_size(&res);
	}
	if (!size || size > U32_MAX || start > U32_MAX - (size - 1))
		return -ERANGE;
	out->start = start;
	out->size = size;
	return 0;
}

int wed_wo_download(u32 start, const u8 *src, size_t len)
{
	void __iomem *dst = ioremap(start, len);

	if (!dst)
		return -ENOMEM;
	memcpy_toio(dst, src, len);
	iounmap(dst);
	return 0;
}

int wed_wo_request(struct wo_linux *c, const char *name,
		   const struct firmware **fw, const u8 **bytes, size_t *len)
{
	int ret = request_firmware(fw, name, c->hw->dev);

	if (!ret) {
		*bytes = (*fw)->data;
		*len = (*fw)->size;
	}
	return ret;
}

void wed_wo_release(const struct firmware *fw) { release_firmware(fw); }

void wed_wo_fw_log(struct wo_linux *c, const u8 *trailer)
{
	dev_info(c->hw->dev, "MTK WED WO Firmware Version: %.10s, Build Time: %.15s\n",
		 trailer + 7, trailer + 17);
	dev_info(c->hw->dev, "MTK WED WO Chip ID %02x Region %d\n",
		 trailer[0], trailer[2]);
}

int wed_wo_scratch(struct wo_linux *c, u32 value)
{
	return regmap_write(c->hw->regs, MTK_WED_SCR0, value);
}

int wed_wo_wait_scratch(struct wo_linux *c, u32 interval, u32 timeout)
{
	u32 val;

	return regmap_read_poll_timeout(c->hw->regs, MTK_WED_SCR0, val, !val,
					interval, timeout);
}

MODULE_FIRMWARE(MT7981_FIRMWARE_WO);
MODULE_FIRMWARE(MT7986_FIRMWARE_WO0);
MODULE_FIRMWARE(MT7986_FIRMWARE_WO1);
MODULE_FIRMWARE(MT7988_FIRMWARE_WO0);
MODULE_FIRMWARE(MT7988_FIRMWARE_WO1);
