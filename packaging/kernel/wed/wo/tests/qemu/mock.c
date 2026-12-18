// SPDX-License-Identifier: GPL-2.0-only
/* Isolated ARM64 virt guest. The kernel owns pages, mappings, IRQ dispatch,
 * synchronization and tasklets. This file supplies the missing device side. */
#include <linux/completion.h>
#include <linux/debug_locks.h>
#include <linux/dma-mapping.h>
#include <linux/firmware.h>
#include <linux/interrupt.h>
#include <linux/irq.h>
#include <linux/irq_work.h>
#include <linux/ktime.h>
#include <linux/smp.h>
#include <linux/mfd/syscon.h>
#include <linux/mm.h>
#include <linux/module.h>
#include <linux/of_address.h>
#include <linux/of_irq.h>
#include <linux/of_reserved_mem.h>
#include "mtk_wed.h"
#include "mtk_wed_wo.h"

#if !defined(CONFIG_DMA_API_DEBUG) || !defined(CONFIG_DEBUG_VM) || \
	!defined(CONFIG_DEBUG_PAGEALLOC_ENABLE_DEFAULT) || !defined(CONFIG_PROVE_LOCKING)
#error Run in the tests/qemu/kernel.sh guest
#endif

MODULE_LICENSE("GPL");
MODULE_DESCRIPTION("WED Rust WO lifetime checks in an ARM64 virt guest");
static bool coherent;
module_param(coherent, bool, 0);

static struct wo_linux *owner;
static size_t cached_pages(void);
static struct mtk_wed_hw hw;
static struct mtk_wed_device dev;
static struct mtk_wed_wo_queue_desc *ring[2];
static u32 regs[128], cpu[128];
static struct irq_work kick;
static int irq;
static bool full;
static unsigned int received, sent, callbacks, irqs, tail, maps, fail_map;
static size_t idle_pages, peak_pages, reference_pages, fragments;
static DECLARE_COMPLETION(idle);
static DECLARE_COMPLETION(in_tasklet);
static bool fail_reset, stopping_irq, hold_rx, race_callback;
static struct {
	void *buf;
	dma_addr_t dma;
	enum dma_data_direction dir;
} buffers[512];

/* Measure underlying compound pages independently of descriptor count. */
static size_t fragment_pages(void)
{
	static struct page *heads[ARRAY_SIZE(buffers)];
	unsigned int i, j, count = 0;
	size_t pages = 0;

	for (i = 0; i < ARRAY_SIZE(buffers); i++) {
		struct page *head;

		if (!buffers[i].buf)
			continue;
		head = virt_to_head_page(buffers[i].buf);
		for (j = 0; j < count; j++)
			if (head == heads[j])
				break;
		if (j == count) {
			heads[count++] = head;
			pages += 1UL << compound_order(head);
		}
	}
	return pages;
}

/* Allocate the original 256+256 CCIF fragments via Linux without running
 * the C driver's mismatched unmap or constructing sk_buffs over test data. */
static int reference(void)
{
	struct page_frag_cache cache[2] = {};
	int i;

	for (i = 0; i < ARRAY_SIZE(buffers); i++) {
		buffers[i].buf = page_frag_alloc(&cache[i / 256], MTK_WED_WO_CMD_LEN,
						 GFP_ATOMIC | GFP_DMA32);
		WARN_ON(!buffers[i].buf);
	}
	reference_pages = fragment_pages();
	pr_info("WED WO C fragment pages %zu live=512\n", reference_pages);
	for (i = 0; i < ARRAY_SIZE(buffers); i++) {
		page_frag_free(buffers[i].buf);
		buffers[i].buf = NULL;
	}
	page_frag_cache_drain(&cache[0]);
	page_frag_cache_drain(&cache[1]);
	return 0;
}

static void *take_ring(struct device *d, size_t size, dma_addr_t *dma, gfp_t gfp)
{
	unsigned int n = !!ring[0];

	WARN_ON(size != 8192 || ring[n]);
	ring[n] = dma_alloc_coherent(d, size, dma, gfp);
	return ring[n];
}

static void drop_ring(struct device *d, size_t size, void *ptr, dma_addr_t dma)
{
	unsigned int n = ring[1] == ptr;

	WARN_ON(cpu[0x50 / 4] & 32 || ring[n] != ptr);
	dma_free_coherent(d, size, ptr, dma);
	ring[n] = NULL;
}

/* Independent page accounting, including a page under construction. */
static size_t allocated_pages, page_refs;
static bool deny_pages;

static struct page *take_page(gfp_t gfp, unsigned int order)
{
	struct page *page;

	if (deny_pages)
		return NULL;
	page = alloc_pages(gfp, order);

	if (page) {
		memset(page_address(page), 0xa5, page_size(page));
		allocated_pages += 1UL << compound_order(page);
		page_refs++;
	}
	return page;
}

static void hold_page(struct page *page)
{
	get_page(page);
	page_refs++;
	fragments++;
}

static void drop_page(struct page *page)
{
	WARN_ON(!page_refs);
	page_refs--;
	if (page_ref_count(page) == 1)
		allocated_pages -= 1UL << compound_order(page);
	put_page(page);
}

static dma_addr_t take_buffer(struct device *d, void *buf, size_t size,
			      enum dma_data_direction dir)
{
	dma_addr_t dma;
	unsigned int i;

	if (++maps == fail_map)
		return DMA_MAPPING_ERROR;
	WARN_ON(!IS_ALIGNED((uintptr_t)buf, ARCH_DMA_MINALIGN));
	WARN_ON(!IS_ALIGNED(size, ARCH_DMA_MINALIGN));
	dma = dma_map_single(d, buf, size, dir);
	for (i = 0; i < ARRAY_SIZE(buffers); i++) {
		if (buffers[i].buf)
			continue;
		buffers[i].buf = buf;
		buffers[i].dma = dma;
		buffers[i].dir = dir;
		return dma;
	}
	WARN_ON(1);
	return DMA_MAPPING_ERROR;
}

static void drop_buffer(struct device *d, dma_addr_t dma, size_t size,
			enum dma_data_direction dir)
{
	unsigned int i;

	for (i = 0; i < ARRAY_SIZE(buffers); i++) {
		if (!buffers[i].buf || buffers[i].dma != dma)
			continue;
		WARN_ON(buffers[i].dir != dir);
		dma_unmap_single(d, dma, size, dir);
		buffers[i].buf = NULL;
		WARN_ON(!fragments);
		fragments--;
		return;
	}
	WARN_ON(1);
}

static u8 *lookup(dma_addr_t dma, enum dma_data_direction dir)
{
	unsigned int i;

	for (i = 0; i < ARRAY_SIZE(buffers); i++)
		if (buffers[i].buf && buffers[i].dma == dma && buffers[i].dir == dir)
			return buffers[i].buf;
	WARN_ON(1);
	return NULL;
}

static void irq_masked(struct irq_data *data) { }
static int irq_set(struct irq_data *data, unsigned int type) { return IRQ_SET_MASK_OK; }
static struct irq_chip chip = {
	.name = "wed-wo-test",
	.irq_mask = irq_masked,
	.irq_unmask = irq_masked,
	.irq_set_type = irq_set,
};

static void inject_irq(struct irq_work *work)
{
	WARN_ON(!in_hardirq());
	irqs++;
	WARN_ON(generic_handle_irq(irq));
}

/* In this fixture the CPU stands in for hardware. Bracket this access with
 * the DMA API, including in the non-coherent configuration. */
static void deliver(struct mtk_wed_mcu_hdr hdr)
{
	struct mtk_wed_wo_queue_desc *desc;
	dma_addr_t dma;
	u32 payload[] = { 1, 123, 456, 789, 123, 1 };
	u8 *ptr;
	const size_t len = ALIGN(MTK_WED_WO_CMD_LEN, ARCH_DMA_MINALIGN);

	tail = (tail + 1) & 255;
	desc = &ring[1][tail];
	WARN_ON(le32_to_cpu(desc->ctrl) != (0x40000000 | (1504U << 16)));
	dma = le32_to_cpu(desc->buf0);
	ptr = lookup(dma, DMA_FROM_DEVICE);
	hdr.length = cpu_to_le16(sizeof(hdr) + sizeof(payload));
	dma_sync_single_for_cpu(hw.dev, dma, len, DMA_FROM_DEVICE);
	memcpy(ptr, &hdr, sizeof(hdr));
	memcpy(ptr + sizeof(hdr), payload, sizeof(payload));
	dma_sync_single_for_device(hw.dev, dma, len, DMA_FROM_DEVICE);
	WRITE_ONCE(desc->ctrl, cpu_to_le32(0xc0000000 | (56U << 16)));
	regs[0x10 / 4] = 2;
}

static void transmit(void)
{
	struct mtk_wed_wo_queue_desc *desc;
	struct mtk_wed_mcu_hdr hdr;
	dma_addr_t dma;
	u32 index = regs[0x28 / 4];
	u8 *ptr;
	const size_t len = ALIGN(MTK_WED_WO_CMD_LEN, ARCH_DMA_MINALIGN);

	WARN_ON(index > 255);
	desc = &ring[0][index];
	dma = le32_to_cpu(desc->buf0);
	ptr = lookup(dma, DMA_TO_DEVICE);
	dma_sync_single_for_cpu(hw.dev, dma, len, DMA_TO_DEVICE);
	memcpy(&hdr, ptr, sizeof(hdr));
	dma_sync_single_for_device(hw.dev, dma, len, DMA_TO_DEVICE);
	WARN_ON(hdr.version || le16_to_cpu(hdr.length) != 33);
	WARN_ON(le32_to_cpu(desc->ctrl) != (0xc0000000 | (33U << 16)));
	sent++;
	if (full)
		return;
	regs[0x3c / 4] = index;
	if (!(le16_to_cpu(hdr.flag) & MTK_WED_WARP_CMD_FLAG_NEED_RSP))
		return;
	WARN_ON(!hdr.seq || !(regs[0x18 / 4] & 2));
	hdr.flag = cpu_to_le16(MTK_WED_WARP_CMD_FLAG_RSP);
	deliver(hdr);
	received++;
	WARN_ON(!irq_work_queue(&kick));
}

static int reg_write(struct regmap *r, u32 reg, u32 value)
{
	u32 *base = (u32 *)r;

	if (r == hw.regs)
		return 0;
	if (base == cpu && reg == 0x50 && !(value & 32) && fail_reset)
		return -EIO;
	WARN_ON(reg >= sizeof(regs));
	WRITE_ONCE(base[reg / 4], value);
	if (base != regs)
		return 0;
	if (reg == 0x0c)
		transmit();
	if (reg == 0x14)
		WRITE_ONCE(regs[0x10 / 4], 0);
	if (reg == 0x18 && value == 0x82 && in_serving_softirq())
		complete(&idle);
	return 0;
}

static int reg_read(struct regmap *r, u32 reg, u32 *value)
{
	u32 *base = (u32 *)r;

	if (r == hw.regs) {
		*value = 0;
		return 0;
	}
	WARN_ON(reg >= sizeof(regs));
	if (base == regs && reg == 0x10 && READ_ONCE(hold_rx)) {
		ktime_t limit = ktime_add_ms(ktime_get(), 1000);

		WARN_ON(!in_serving_softirq() || raw_smp_processor_id() != 1);
		complete(&in_tasklet);
		while (!smp_load_acquire(&stopping_irq)) {
			if (WARN_ON(ktime_after(ktime_get(), limit)))
				break;
			cpu_relax();
		}
	}
	*value = READ_ONCE(base[reg / 4]);
	return 0;
}

static void update(struct mtk_wed_device *d, struct mtk_wed_wo_rx_stats *report)
{
	WARN_ON(d != &dev || le32_to_cpu(report->rx_byte_cnt) != 789);
	if (READ_ONCE(hold_rx)) {
		WARN_ON(!in_serving_softirq() || !READ_ONCE(stopping_irq));
		WRITE_ONCE(race_callback, true);
	} else {
		callbacks++;
	}
}

static struct device_node nodes[4];
static struct reserved_mem regions[] = {
	{ .base = 0x47d80000, .size = 0x40000 },
	{ .base = 0x47dc0000, .size = 0x240000 },
};
static struct device_node *phandle_node(struct device_node *n, const char *name, int idx)
{
	if (!strcmp(name, "memory-region"))
		return &nodes[idx];
	return &nodes[!strcmp(name, "mediatek,wo-ilm") ? 2 : 3];
}
static int ilm(struct device_node *n, int idx, struct resource *res)
{
	res->start = 0x151e0000;
	res->end = res->start + 0x8000 - 1;
	return 0;
}
static int get_fw(const struct firmware **out, const char *name, struct device *d)
{
	static u8 bytes[204];
	static const struct firmware image = { .data = bytes, .size = sizeof(bytes) };
	const u32 addr[] = { 0x151e0000, 0x47d80000, 0x47dc0000 };
	int i;

	WARN_ON(strcmp(name, MT7981_FIRMWARE_WO));
	for (i = 0; i < ARRAY_SIZE(addr); i++) {
		struct mtk_wed_fw_region r = { .addr = cpu_to_le32(addr[i]), .len = cpu_to_le32(3) };

		memcpy(bytes + 48 + i * 40, &r, sizeof(r));
	}
	bytes[170] = 3;
	*out = &image;
	return 0;
}

#undef dma_map_single
#undef dma_unmap_single
#undef ioremap
#undef iounmap
#undef memcpy_toio
#undef alloc_pages
#define alloc_pages take_page
#define get_page hold_page
#define put_page drop_page
#define dma_map_single take_buffer
#define dma_unmap_single drop_buffer
#define dma_alloc_coherent take_ring
#define dma_free_coherent drop_ring
#define of_parse_phandle phandle_node
#define of_node_put(p) ((void)(p))
#define of_reserved_mem_lookup(p) (&regions[(p) - nodes])
#define of_address_to_resource ilm
#define of_device_is_compatible(p,name) true
#define of_property_match_string(p,prop,name) (strcmp(name,"wo-emi") != 0)
#define irq_of_parse_and_map(p,idx) irq
#define syscon_regmap_lookup_by_phandle(p,name) ((void *)((name) ? cpu : regs))
#define regmap_read reg_read
#define regmap_write reg_write
#define ioremap(addr,len) ((void __iomem *)(uintptr_t)(addr))
#define iounmap(p) ((void)(p))
#define memcpy_toio(dst,src,len) ((void)(src))
#define request_irq(num,fn,flags,name,ctx) request_irq(num,fn,flags,name,owner = (ctx))
#define free_irq(num,ctx) do { \
	smp_store_release(&stopping_irq, true); \
	free_irq(num,ctx); \
	owner = NULL; \
} while (0)
#define request_firmware get_fw
#define release_firmware(fw) ((void)(fw))
#include "wed_rs/wo/bridge.c"

static size_t cached_pages(void)
{
	WARN_ON(page_refs < fragments || page_refs > fragments + 1);
	return allocated_pages - fragment_pages();
}

static int command(void)
{
	u8 payload = 7;
	int ret = mtk_wed_mcu_msg_update(&dev, MTK_WED_WO_CMD_RXCNT_INFO, &payload, 1);

	if (ret)
		return ret;
	WARN_ON(!wait_for_completion_timeout(&idle, 2 * HZ));
	WARN_ON(sent == 0 || callbacks != irqs || received != irqs);
	return 0;
}

static void interrupt_peer(void *unused)
{
	WARN_ON(!in_hardirq() || raw_smp_processor_id() != 1);
	WARN_ON(generic_handle_irq(irq));
}

static void failed_stop(void)
{
	struct wo_linux *held = owner;
	struct mtk_wed_mcu_hdr event = { .cmd = MTK_WED_WO_EVT_RXCNT_INFO };

	WARN_ON(!irq_has_action(irq));
	irq_work_sync(&kick);
	fail_reset = true;
	stopping_irq = false;
	race_callback = false;
	WRITE_ONCE(hold_rx, true);
	reinit_completion(&in_tasklet);
	deliver(event);
	WARN_ON(smp_call_function_single(1, interrupt_peer, NULL, false));
	WARN_ON(!wait_for_completion_timeout(&in_tasklet, HZ));
	/* CPU1 is in the tasklet, before it can call into mt76. Let it finish
	 * only when CPU0 enters free_irq. tasklet_kill must drain the callback
	 * before stop can return, even though the reset did not take effect. */
	WARN_ON(mtk_wed_wo_stop_cpu(hw.wed_wo));
	WARN_ON(!READ_ONCE(race_callback) || irq_has_action(irq));
	WARN_ON(held->tasklet.state || owner || regs[0x18 / 4] || fragments != 260);
	hw.wed_dev = NULL;
	mtk_wed_wo_deinit(&hw);
	WARN_ON(!hw.wed_wo || !ring[0] || !ring[1]);
	WARN_ON(wed_wo_tx_count(&hw) != 4 || wed_wo_tx_peak(&hw) != 256);
	WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, NULL, 0, false) != -ENODEV);
	WRITE_ONCE(hold_rx, false);
	fail_reset = false;
}

static int action(const char *text, const struct kernel_param *kp)
{
	unsigned int i;
	u8 payload = 1;

	if (!debug_locks || !hw.dev)
		return -EINVAL;
	if (sysfs_streq(text, "reference"))
		return reference();
	if (sysfs_streq(text, "failures")) {
		unsigned int failures[] = { 1, 4, 5, 128, 259, 260 };

		for (i = 0; i < ARRAY_SIZE(failures); i++) {
			maps = 0;
			fail_map = failures[i];
			WARN_ON(mtk_wed_wo_init(&hw) != -ENOMEM);
			WARN_ON(fragments || fragment_pages() || allocated_pages || page_refs);
			WARN_ON(hw.wed_wo || ring[0] || ring[1]);
		}
		fail_map = 0;
	} else if (sysfs_streq(text, "attach")) {
		memset(regs, 0, sizeof(regs));
		full = false;
		reinit_completion(&idle);
		tail = 0;
		hw.wed_dev = &dev;
		WARN_ON(mtk_wed_wo_init(&hw));
		WARN_ON(wed_wo_tx_count(&hw) != 4 || wed_wo_tx_peak(&hw) != 4);
		idle_pages = fragment_pages();
		WARN_ON(fragments != 260 || page_refs != 260);
		WARN_ON(idle_pages != (reference_pages == 208 ? 100 : 130));
	} else if (sysfs_streq(text, "oom")) {
		/* The fourth outstanding message needs a new page. A single
		 * retirement must permit progress even if reclaim cannot help. */
		deny_pages = full = true;
		for (i = 0; i < 3; i++)
			WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false));
		WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false) != -ENOMEM);
		WARN_ON(regs[0x28 / 4] != 3);
		regs[0x3c / 4] = 1;
		WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false));
		WARN_ON(regs[0x28 / 4] != 4 || fragments != 260 || page_refs != 260);
		WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false) != -ENOMEM);
		regs[0x3c / 4] = 4;
		deny_pages = full = false;
	} else if (sysfs_streq(text, "request")) {
		for (i = 0; i < 512; i++)
			WARN_ON(command());
	} else if (sysfs_streq(text, "fill") || sysfs_streq(text, "back-to-back")) {
		if (sysfs_streq(text, "back-to-back")) {
			/* Catch up, then stall while the old guard still pins a page. */
			WARN_ON(!full);
			regs[0x3c / 4] = regs[0x28 / 4];
		}
		full = true;
		for (i = 0; i < 255; i++)
			WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false));
		WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false) != -ENOMEM);
		WARN_ON(wed_wo_tx_count(&hw) != 256 || wed_wo_tx_peak(&hw) != 256);
		peak_pages = fragment_pages();
		WARN_ON(peak_pages > reference_pages || cached_pages());
	} else if (sysfs_streq(text, "retry") || sysfs_streq(text, "pending")) {
		/* Failed maps cannot consume a slot. Also stop mid-retry. */
		bool pending = sysfs_streq(text, "pending");
		unsigned int idx, j;

		full = true;
		for (i = 0; i < 255; i++) {
			idx = regs[0x28 / 4];
			if (i >= 3) {
				for (j = 0; j < 20; j++) {
					int ret;

					fail_map = maps + 1;
					ret = mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false);
					WARN_ON(ret != -ENOMEM || regs[0x28 / 4] != idx);
					WARN_ON(fragments != 257 + i);
				}
				fail_map = 0;
				if (pending)
					break;
			}
			WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false));
		}
		WARN_ON(wed_wo_tx_count(&hw) != (pending ? 4 : 256) || wed_wo_tx_peak(&hw) != 256);
		WARN_ON(fragments != (pending ? 260 : 512));
		WARN_ON(allocated_pages > reference_pages || page_refs != fragments);
		WARN_ON(pending && allocated_pages != idle_pages);
	} else if (sysfs_streq(text, "scatter")) {
		/* A 32 KiB backing page fits 21 frames. Leave one fragment of
		 * each in flight, then refill before the next idle interval. */
		unsigned int n;

		for (n = 0; n < 4; n++) {
			for (i = 0; i < 12; i++) {
				regs[0x3c / 4] = (regs[0x3c / 4] + 21) & 255;
				WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false));
			}
			for (i = 0; i < 240; i++)
				WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false));
			WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false) != -ENOMEM);
			WARN_ON(fragment_pages() != peak_pages || cached_pages());
		}
	} else if (sysfs_streq(text, "recover")) {
		full = false;
		regs[0x3c / 4] = regs[0x28 / 4];
		WARN_ON(command());
		WARN_ON(fragment_pages() > idle_pages + 8 || cached_pages());
	} else if (sysfs_streq(text, "settle")) {
		WARN_ON(command());
		WARN_ON(fragments != 260 || fragment_pages() != idle_pages || cached_pages());
	} else if (sysfs_streq(text, "switch") || sysfs_streq(text, "partial") ||
		   sysfs_streq(text, "finish")) {
		unsigned int n = sysfs_streq(text, "switch") ? 255 :
				 sysfs_streq(text, "partial") ? 253 : 2;

		full = true;
		for (i = 0; i < n; i++)
			WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false));
		WARN_ON(fragments != (n == 253 ? 510 : 512) || cached_pages());
		if (n == 255)
			WARN_ON(allocated_pages != 226);
		if (n == 2)
			WARN_ON(allocated_pages != (reference_pages == 208 ? 196 : 256));
	} else if (sysfs_streq(text, "sweep")) {
		unsigned int n;
		size_t max_pages = 0, over = 0;

		/* After each possible stalled burst, release the queue and
		 * immediately saturate it before the guard can be retired. */
		for (n = 1; n < 256; n++) {
			size_t pages;

			full = true;
			for (i = 0; i < n; i++)
				WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false));
			if (n >= 3 && n < 255) {
				/* Force failure both within a page and at a refill. */
				fail_map = maps + 1;
				WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false) != -ENOMEM);
				fail_map = 0;
				WARN_ON(fragments != n + 257);
			}
			regs[0x3c / 4] = regs[0x28 / 4];
			for (i = 0; i < 255; i++)
				WARN_ON(mtk_wed_mcu_send_msg(hw.wed_wo, 1, 14, &payload, 1, false));
			pages = fragment_pages();
			WARN_ON(pages != allocated_pages || page_refs != fragments);
			max_pages = max(pages, max_pages);
			if (pages > reference_pages)
				over++;
			WARN_ON(fragments != 512 || wed_wo_tx_count(&hw) != 256);
			full = false;
			regs[0x3c / 4] = regs[0x28 / 4];
			WARN_ON(command() || command());
			WARN_ON(fragments != 260 || fragment_pages() != idle_pages || cached_pages());
			cond_resched();
		}
		pr_info("WED WO sweep 255 lengths, max pages %zu, above reference %zu\n",
			max_pages, over);
		WARN_ON(over || max_pages != (reference_pages == 208 ? 196 : 256));
	} else if (sysfs_streq(text, "failed-stop")) {
		failed_stop();
	} else if (sysfs_streq(text, "detach")) {
		irq_work_sync(&kick);
		WARN_ON(!mtk_wed_wo_stop_cpu(hw.wed_wo));
		mtk_wed_wo_deinit(&hw);
		WARN_ON(wed_wo_tx_count(&hw) || wed_wo_tx_peak(&hw));
		WARN_ON(fragments || fragment_pages() || allocated_pages || page_refs);
		WARN_ON(hw.wed_wo || ring[0] || ring[1]);
	} else {
		return -EINVAL;
	}
	pr_info("WED WO %s fragment pages %zu cache-only %zu fragments=%zu irq=%u\n",
		text, fragment_pages(), cached_pages(), fragments, irqs);
	return 0;
}
static const struct kernel_param_ops ops = { .set = action };
module_param_cb(action, &ops, NULL, 0200);

static int __init install(void)
{
	int ret;

	hw.dev = root_device_register("wed-wo");
	if (IS_ERR(hw.dev))
		return PTR_ERR(hw.dev);
	hw.dev->dma_coherent = coherent;
	ret = dma_coerce_mask_and_coherent(hw.dev, DMA_BIT_MASK(32));
	if (ret)
		goto fail;
	irq = irq_alloc_descs(-1, 1, 1, NUMA_NO_NODE);
	if (irq < 0) {
		ret = irq;
		goto fail;
	}
	irq_set_chip_and_handler(irq, &chip, handle_simple_irq);
	irq_clear_status_flags(irq, IRQ_NOREQUEST);
	init_irq_work(&kick, inject_irq);
	hw.version = dev.version = 2;
	dev.hw = &hw;
	hw.wed_dev = &dev;
	dev.wlan.update_wo_rx_stats = update;
	return 0;
fail:
	root_device_unregister(hw.dev);
	return ret;
}

static void __exit uninstall(void)
{
	WARN_ON(!debug_locks || hw.wed_wo || irqs != 1036 + (coherent ? 510 : 4));
	irq_free_descs(irq, 1);
	root_device_unregister(hw.dev);
}
module_init(install);
module_exit(uninstall);
