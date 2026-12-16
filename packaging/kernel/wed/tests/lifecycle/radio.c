// SPDX-License-Identifier: GPL-2.0-only
/* A separately unloadable caller of the exact patched mt7915 probe. Supply
 * in-memory offsets and callbacks instead of real PCI or platform resources. */
#include <linux/module.h>
#include <linux/dma-mapping.h>
#include <linux/platform_device.h>
#include "capacity.h"

MODULE_DESCRIPTION("WED guest WLAN consumer");
MODULE_LICENSE("GPL");
static int domain = -1, expected = 1, slot, mapped;
static bool wed_enable = true, poison, retry;
static unsigned int mismatch;
module_param(domain, int, 0);
module_param(expected, int, 0);
module_param(slot, int, 0);
module_param(wed_enable, bool, 0);
module_param(poison, bool, 0);
module_param(mismatch, uint, 0);
module_param(retry, bool, 0);
static struct mt7915_dev {
	struct {
		struct { struct mtk_wed_device wed; } mmio;
		struct device *dev, *dma_dev;
		u32 rx_token_size;
	} mt76;
} radio;
static struct mtk_wed_device *const wed = &radio.mt76.mmio.wed;
static struct platform_device *axi;
static struct pci_dev pci;
static struct pci_bus bus;
static u32 regs[32];
static const struct resource bar = DEFINE_RES_MEM(0x100000, sizeof(regs));
#undef pci_domain_nr
#define pci_domain_nr(b) ((int)(b)->number)
#define devm_ioremap(dev, start, len) (mapped++, (void __iomem *)regs)
#define is_mt7981(m) (domain < 0)
#define is_mt798x(m) (domain < 0)
#define is_mt7915(m) false
/* Keep the real provider and probe, including the compile-time ID bound.
 * Substitute the other product's values at the consumer boundary only.
 */
static bool negotiate(u32 ring, u32 npkt)
{
	if (mismatch & BIT(0))
		ring = ring == 512 ? 1536 : 512;
	if (mismatch & BIT(1))
		npkt = npkt == 4096 ? 12288 : 4096;
	return mtk_wed_ax3000t_profile(ring, npkt);
}
#define mtk_wed_ax3000t_profile negotiate
enum { MT_INT_WED_SOURCE_CSR = 4, MT_INT_WED_MASK_CSR = 8,
       MT_WFDMA_EXT_CSR_BASE = 12, MT_TXQ_WED_RING_BASE = 16,
       MT_RXQ_WED_RING_BASE = 20, MT_WPDMA_GLO_CFG = 24,
       MT_RXQ_WED_DATA_RING_BASE = 28, MT_INT_SOURCE_CSR = 32,
       MT_INT_MASK_CSR = 36, MT_RX_BUF_SIZE = 2048 };
static u32 mt7915_wed_init_buf(void *buf, dma_addr_t addr, int token) { return 76; }
static u32 mt76_wed_init_rx_buf(struct mtk_wed_device *d, int n) { return 0; }
static void mt76_wed_release_rx_buf(struct mtk_wed_device *d) {}
#define mt76_wed_offload_enable NULL
#define mt76_wed_offload_disable NULL
#define mt7915_mmio_wed_update_rx_stats NULL
#define mt7915_mmio_wed_reset NULL
#define mt7915_mmio_wed_reset_complete NULL
#include "probe.h"

static bool pci_released;

static void release_pci(struct device *dev)
{
	WARN_ON(dev != &pci.dev || pci_released);
	pci_released = true;
}

static void check_probe(void)
{
	void *device = domain < 0 ? (void *)axi : (void *)&pci;
	int irq = -1;
	int ret;

	mapped = 0;
	ret = mt7915_mmio_wed_init(&radio, device, domain >= 0, &irq);
	WARN_ON(ret != expected);
	if (ret == 1) {
		WARN_ON(!wed->ops || wed->wdma_idx != slot || irq != wed->irq);
	} else {
		WARN_ON(wed->ops || irq != -1);
		if (mismatch && !retry)
			WARN_ON(mapped != 1 || wed->wlan.ax_rx_ring_size ||
				radio.mt76.rx_token_size || radio.mt76.dma_dev);
		if (!wed_enable || retry)
			WARN_ON(mapped);
	}
	pr_info("WED consumer domain=%d enable=%d mismatch=%u retry=%d result=%d mapped=%d\n",
		domain, wed_enable, mismatch, retry, ret, mapped);
}

static int __init load(void)
{
	if (domain < 0) {
		axi = platform_device_register_simple("wed-consumer", -1, &bar, 1);
		if (IS_ERR(axi))
			return PTR_ERR(axi);
		radio.mt76.dev = &axi->dev;
	} else {
		bus.number = domain;
		pci.bus = &bus;
		pci.resource[0] = bar;
		pci.dev.release = release_pci;
		pci.dev.init_name = "wed-pci";
		if (device_register(&pci.dev)) {
			put_device(&pci.dev);
			return -ENODEV;
		}
		radio.mt76.dev = &pci.dev;
	}
	check_probe();
	return 0;
}

static void __exit unload(void)
{
	if (wed->ops) {
		if (poison)
			wed->last_error = -EHWPOISON;
		mtk_wed_device_detach(wed);
		WARN_ON(wed->ops || wed->hw || wed->wlan.init_buf);
		WARN_ON(wed->last_error != (poison ? -EHWPOISON : 0));
		if (poison) {
			/* Probe the same device before its storage goes away. */
			retry = true;
			expected = -EHWPOISON;
			check_probe();
		}
	}
	if (domain < 0)
		platform_device_unregister(axi);
	else {
		device_unregister(&pci.dev);
		/* Unlike a real PCI device, both the synthetic device and its
		 * release callback live in this unloadable module. A managed link
		 * drops its consumer reference on device_link_wq after unregister.
		 */
		device_link_wait_removal();
		WARN_ON(!pci_released);
	}
}
module_init(load);
module_exit(unload);
