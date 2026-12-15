// SPDX-License-Identifier: GPL-2.0-only
/* Test-only IRQ chip in the isolated ARM64 guest. The production regmap
 * accessors run in a requested IRQ and in the tasklet scheduled by it.
 */
#include <linux/completion.h>
#include <linux/debug_locks.h>
#include <linux/dma-mapping.h>
#include <linux/interrupt.h>
#include <linux/irq.h>
#include <linux/irq_work.h>
#include <linux/module.h>
#include <linux/platform_device.h>
#include "mtk_eth_soc.h"
#include "mtk_wed.h"
#include "wed_rs/bridge.h"
#include "original.h"

#if !defined(CONFIG_PROVE_LOCKING) || !defined(CONFIG_DEBUG_ATOMIC_SLEEP)
#error Run the tests/qemu/kernel.sh guest
#endif

MODULE_LICENSE("GPL");
MODULE_DESCRIPTION("WED IRQ C/Rust differential in hardirq and softirq context");

/* Link the whole WED object without an Ethernet controller. */
void mtk_eth_set_dma_device(struct mtk_eth *eth, struct device *d) { WARN_ON(1); }
void __mtk_ppe_check_skb(struct mtk_ppe *ppe, struct sk_buff *skb, u16 hash) { WARN_ON(1); }
int mtk_flow_offload_cmd(struct mtk_eth *eth, struct flow_cls_offload *cls, int index)
{
	WARN_ON(1);
	return -ENODEV;
}

/* panic_on_warn=1 in the disposable guest makes all assertions fatal. */
#define CHECK(test) WARN_ON_ONCE(!(test))
#define REG(bank, reg) ((bank).words[(reg) / 4])
#define LATE BIT(7)
#define MAIN_RX BIT(22)
#define WIFI_MASK (MAIN_RX | BIT(23) | BIT(30) | BIT(31))
struct sample {
	u32 offset, value, write;
};
struct bank {
	u32 words[0x1000 / 4];
	struct mtk_wed_device dev;
	struct mtk_wed_hw hw;
	/* Mask in hardirq, then mask/ack/rearm in up to three tasklets. */
	struct sample events[3 + 3 * 10];
	u32 used, pending;
};
static struct bank ref, dut;
static int line;
static u32 mask, polls, fail_after;
static struct napi_struct napi;
static bool napi_trial;
static DEFINE_SPINLOCK(irq_lock);
static DECLARE_COMPLETION(done);

static void record(struct bank *b, u32 reg, u32 value, bool write)
{
	CHECK(b->used < ARRAY_SIZE(b->events));
	CHECK(b->used < 3 ? in_hardirq() : in_serving_softirq());
	b->events[b->used++] = (struct sample){ reg, value, write };
	/* Force the error publication after the tasklet's first status check,
	 * while the rearm is in flight. Do not enter regmap recursively.
	 */
	if (b == &dut && b->used == fail_after)
		wed_linux_set_error(&dut.dev, -EIO);
}

static int mem_read(void *context, u32 reg, u32 *value)
{
	struct bank *b = context;

	if (reg == MTK_WED_RESET)
		return -EIO;
	*value = REG(*b, reg);
	record(b, reg, *value, false);
	/* A separate cause arrives during the first sample. The ACK must leave
	 * that bit pending, even when mt76 asked for every ordinary cause.
	 */
	if (b->used <= 10 && (reg == MTK_WED_INT_STATUS || reg == MTK_WED_EXT_INT_STATUS))
		REG(*b, reg) |= LATE;
	return 0;
}

static int mem_write(void *context, u32 reg, u32 value)
{
	struct bank *b = context;

	record(b, reg, value, true);
	if (reg == MTK_WED_INT_STATUS || reg == MTK_WED_EXT_INT_STATUS)
		REG(*b, reg) &= ~value;
	else
		REG(*b, reg) = value;
	return 0;
}

static const struct regmap_config config = {
	.name = "wed_test",
	.fast_io = true,
	.reg_bits = 32,
	.reg_stride = 4,
	.val_bits = 32,
	.max_register = sizeof(dut.words) - 4,
	.reg_read = mem_read,
	.reg_write = mem_write,
};

static const struct regmap_config mmio_config = {
	.name = "wed_mmio",
	.reg_bits = 32,
	.reg_stride = 4,
	.val_bits = 32,
	.max_register = sizeof(dut.words) - 4,
};

static void bottom_half(struct tasklet_struct *t)
{
	u32 restore = WIFI_MASK;
	unsigned long flags;

	CHECK(in_serving_softirq() && !in_hardirq());
	/* mt7915_irq_tasklet masks again before sampling status. */
	mtk_wed_irq_set_mask(&ref.dev, 0);
	wed_rs_irq_set_mask(&dut.dev, 0);
	ref.pending = mtk_wed_irq_get(&ref.dev, mask);
	dut.pending = wed_rs_irq_get(&dut.dev, mask);
	CHECK(ref.pending == dut.pending);
	if (napi_trial && (ref.pending & MAIN_RX))
		restore &= ~MAIN_RX;
	/* As in mt76_set_irq_mask, the caller holds its own mask lock. */
	spin_lock_irqsave(&irq_lock, flags);
	/* A failed start or reset blocks rearming even when mt76 requests it. */
	mtk_wed_irq_set_mask(&ref.dev, dut.dev.last_error ? 0 : restore);
	wed_rs_irq_set_mask(&dut.dev, restore);
	if (fail_after)
		mtk_wed_irq_set_mask(&ref.dev, 0);
	spin_unlock_irqrestore(&irq_lock, flags);
	if (napi_trial && (ref.pending & MAIN_RX))
		napi_schedule(&napi);
	else
		complete(&done);
}
static DECLARE_TASKLET(bottom, bottom_half);

static int rx_poll(struct napi_struct *n, int budget)
{
	CHECK(in_serving_softirq() && !in_hardirq() && budget > 1);
	CHECK(REG(dut, MTK_WED_INT_MASK) == (WIFI_MASK & ~MAIN_RX));
	if (++polls == 1) {
		/* New RX status while masked. Exhaust one NAPI budget, then
		 * complete. The rescheduled tasklet must see the second event.
		 */
		REG(ref, MTK_WED_INT_STATUS) |= MAIN_RX;
		REG(dut, MTK_WED_INT_STATUS) |= MAIN_RX;
		return budget;
	}
	CHECK(napi_complete_done(n, 1));
	tasklet_schedule(&bottom);
	return 1;
}

static irqreturn_t top_half(int irq, void *opaque)
{
	CHECK(in_hardirq() && irqs_disabled() && irq == line && opaque == &dut);
	mtk_wed_irq_set_mask(&ref.dev, 0);
	wed_rs_irq_set_mask(&dut.dev, 0);
	tasklet_schedule(&bottom);
	return IRQ_HANDLED;
}

static void deliver(struct irq_work *work)
{
	CHECK(!generic_handle_irq(line));
}
static struct irq_work work = IRQ_WORK_INIT_HARD(deliver);

static void exercise(u32 version, u32 flows, u32 requested, int error, bool mmio)
{
	u32 status = napi_trial ? MAIN_RX : 0xa5c34b6d & ~LATE;
	u32 ext = MTK_WED_EXT_INT_STATUS_WPDMA_MID_RDY;
	bool blocked = error || fail_after;

	if (!flows || (!requested && version == 2))
		ext |= MTK_WED_EXT_INT_STATUS_TKID_WO_PYLD;
	mask = requested;
	polls = 0;
	ref.hw.version = ref.dev.version = version;
	dut.hw.version = dut.dev.version = version;
	ref.hw.num_flows = flows;
	wed_linux_set_flows(&dut.dev, flows);
	wed_linux_set_error(&dut.dev, error);
	ref.used = dut.used = 0;
	REG(ref, MTK_WED_INT_STATUS) = REG(dut, MTK_WED_INT_STATUS) = status;
	REG(ref, MTK_WED_EXT_INT_STATUS) = REG(dut, MTK_WED_EXT_INT_STATUS) = ext;
	CHECK(irq_work_queue(&work));
	CHECK(wait_for_completion_timeout(&done, 5 * HZ));
	irq_work_sync(&work);
	CHECK(dut.dev.last_error == (fail_after ? -EIO : error));
	CHECK(!memcmp(ref.words, dut.words, sizeof(ref.words)));
	CHECK(dut.pending == (napi_trial ? 0 : status & requested));
	if (mmio) {
		/* RAM retains the last ACK written by the Linux MMIO backend. */
		CHECK(REG(dut, MTK_WED_INT_STATUS) == dut.pending);
		CHECK(REG(dut, MTK_WED_EXT_INT_STATUS) == ext);
	} else {
		CHECK(ref.used == (napi_trial ? 33 : (fail_after ? 16 : 13)));
		CHECK(ref.used == dut.used);
		CHECK(!memcmp(ref.events, dut.events, ref.used * sizeof(*ref.events)));
		CHECK(REG(dut, MTK_WED_INT_STATUS) == ((status & ~requested) | LATE));
		CHECK(REG(dut, MTK_WED_EXT_INT_STATUS) == (napi_trial ? 0 : LATE));
	}
	CHECK(polls == (napi_trial ? 3 : 0));
	CHECK(!!REG(dut, MTK_WED_INT_MASK) == !blocked);
	CHECK(!!REG(dut, MTK_WED_EXT_INT_MASK) == !blocked);
	CHECK(!!(REG(dut, MTK_WED_EXT_INT_MASK) & MTK_WED_EXT_INT_STATUS_TKID_WO_PYLD)
	      == (flows && !blocked));
}

static void exercise_bank(bool mmio)
{
	int v, flows, bit;

	if (mmio) {
		ref.hw.regs = regmap_init_mmio(NULL, (void __iomem *)ref.words, &mmio_config);
		dut.hw.regs = regmap_init_mmio(NULL, (void __iomem *)dut.words, &mmio_config);
	} else {
		ref.hw.regs = regmap_init(NULL, NULL, &ref, &config);
		dut.hw.regs = regmap_init(NULL, NULL, &dut, &config);
	}
	CHECK(!IS_ERR(ref.hw.regs) && !IS_ERR(dut.hw.regs));
	/* A regmap error must never count as a successful zero read. */
	CHECK(wed_linux_poll(&dut.dev, MTK_WED_RESET, U32_MAX, 0, 0, 1000) == mmio);
	for (v = 1; v <= 3; v++) {
		for (flows = 0; flows <= 1; flows++) {
			for (bit = 0; bit < 32; bit++)
				exercise(v, flows, BIT(bit), 0, mmio);
			exercise(v, flows, 0, 0, mmio);
			exercise(v, flows, U32_MAX, 0, mmio);
			exercise(v, flows, U32_MAX, -EIO, mmio);
			exercise(v, flows, U32_MAX, -EHWPOISON, mmio);
			if (mmio)
				continue;
			/* Rearm operations 11..13 write and read back EXT_INT_MASK,
			 * then write INT_MASK. Force the race at each step.
			 */
			for (fail_after = 11; fail_after <= 13; fail_after++)
				exercise(v, flows, U32_MAX, 0, false);
			fail_after = 0;
		}
	}
	if (!mmio) {
		napi_trial = true;
		exercise(2, 0, WIFI_MASK, 0, false);
		exercise(2, 1, WIFI_MASK, 0, false);
		napi_trial = false;
	} else {
		wed_linux_write(&dut.dev, MTK_WED_CTRL, 0x5af0);
		wed_linux_update(&dut.dev, MTK_WED_CTRL, 0xff, 0x10003);
		CHECK(wed_linux_read(&dut.dev, MTK_WED_CTRL) == 0x15a03);
		CHECK(!wed_linux_poll(&dut.dev, MTK_WED_CTRL, 0xff, 0, 0, 20));
		CHECK(!wed_linux_poll(&dut.dev, MTK_WED_CTRL, 0xff, 3, 0, 0));
	}
	regmap_exit(ref.hw.regs);
	regmap_exit(dut.hw.regs);
}

/* Exercise access.c with RAM behind each MMIO window. Include one mapped
 * guard word after each allowed range to catch writes past the last slot.
 */
static void check_windows(void)
{
	struct mtk_wed_device *d = &dut.dev;
	static struct resource res = DEFINE_RES_MEM(0x18000000, 16);
	static struct platform_device radio;
	static struct pci_dev pci;
	static u32 wifi[5] = { 0, 0, 0, 0, 0x99 };
	u32 last = MTK_WDMA_WRBK_SIDX_CFG;

	dut.hw.wdma = (void __iomem *)dut.words;
	REG(dut, last + 4) = 0x77;
	wed_linux_wdma_write(d, last, 0x12345678);
	wed_linux_wdma_write(d, last - 1, 0);
	wed_linux_wdma_write(d, last + 1, 0);
	wed_linux_wdma_write(d, last + 4, 0);
	CHECK(wed_linux_wdma_read(d, last) == 0x12345678);
	CHECK(!wed_linux_wdma_read(d, last + 4) && REG(dut, last + 4) == 0x77);
	CHECK(wed_linux_wdma_poll(d, last, 0xff, 0x78, 0, 10));
	CHECK(!wed_linux_wdma_poll(d, last + 4, 0xff, 0x77, 0, 10));
	CHECK(!wed_linux_wdma_poll(d, last, 0xff, 0x78, 0, 0));
	CHECK(!wed_linux_wdma_poll(d, last, 0xff, 0x79, 0, 10));

	dut.hw.dev = root_device_register("wed-irq");
	CHECK(!IS_ERR(dut.hw.dev));
	CHECK(!dma_coerce_mask_and_coherent(dut.hw.dev, DMA_BIT_MASK(32)));
	d->wlan.platform_dev = &radio;
	d->wlan.bus_type = MTK_WED_BUS_AXI;
	d->wlan.base = (void __iomem *)wifi;
	d->wlan.phy_base = res.start;
	d->wlan.wpdma_rx_glo = res.start + 12;
	CHECK(wed_linux_prepare(d) == -EINVAL);
	radio.resource = &res;
	radio.num_resources = 1;
	CHECK(!wed_linux_prepare(d));
	wed_linux_wifi_write(d, 12, 0x1234);
	wed_linux_wifi_write(d, 8, 1);
	wed_linux_wifi_write(d, 16, 1);
	CHECK(wed_linux_wifi_read(d, 12) == 0x1234);
	CHECK(!wed_linux_wifi_read(d, 16) && !wifi[2] && wifi[4] == 0x99);
	res.end--;
	CHECK(wed_linux_prepare(d) == -EINVAL);
	d->wlan.wpdma_rx_glo = res.start + 3;
	CHECK(wed_linux_prepare(d) == -EINVAL);
	d->wlan.wpdma_rx_glo = res.start - 4;
	CHECK(wed_linux_prepare(d) == -EINVAL);
	/* A valid four-byte register can end exactly at the 32-bit boundary. */
	d->wlan.pci_dev = &pci;
	d->wlan.bus_type = MTK_WED_BUS_PCIE;
	pci.resource[0].start = d->wlan.phy_base = U32_MAX - 15;
	pci.resource[0].end = U32_MAX;
	d->wlan.wpdma_rx_glo = U32_MAX - 3;
	CHECK(!wed_linux_prepare(d));
	pci.resource[0].end--;
	CHECK(wed_linux_prepare(d) == -EINVAL);
	pci.resource[0].start += 1ULL << 32;
	pci.resource[0].end += (1ULL << 32) + 1;
	CHECK(wed_linux_prepare(d) == -EINVAL);
	root_device_unregister(dut.hw.dev);
}

static int __init install(void)
{
	struct net_device *ndev = alloc_netdev_dummy(0);

	CHECK(ndev);
	netif_napi_add(ndev, &napi, rx_poll);
	napi_enable(&napi);
	ref.dev.hw = &ref.hw;
	dut.dev.hw = &dut.hw;
	line = irq_alloc_desc(NUMA_NO_NODE);
	CHECK(line > 0);
	irq_set_chip_and_handler(line, &dummy_irq_chip, handle_simple_irq);
	irq_clear_status_flags(line, IRQ_NOREQUEST);
	CHECK(!request_irq(line, top_half, 0, "wed_irq_test", &dut));
	exercise_bank(false);
	exercise_bank(true);
	free_irq(line, &dut);
	tasklet_kill(&bottom);
	irq_free_desc(line);
	napi_disable(&napi);
	netif_napi_del(&napi);
	free_netdev(ndev);
	check_windows();
	CHECK(debug_locks);
	pr_info("WED IRQ matched 408 cases, 24 blocked and 18 revoked rearms, 2 NAPI tests\n");
	return 0;
}

static void __exit uninstall(void) {}
module_init(install);
module_exit(uninstall);
