// SPDX-License-Identifier: GPL-2.0-only
/* Exercise the exact probe.c syscall boundary using synthetic DT resources;
 * no Linux device or mapping is opened by this host fixture.
 */
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef uint64_t u64;
#define MTK_ETH_SRAM_OFFSET 0x40000
#define MTK_QDMA_RING_SIZE 2048
#define MTK_QDMA 1
#define MTK_HAS_CAPS(flags, mask) (((flags) & (mask)) == (mask))
#define IORESOURCE_MEM 0x200
#define __iomem
#define __force
#define IS_ERR(ptr) ((uintptr_t)(ptr) > UINTPTR_MAX - 4095)
#define PTR_ERR(ptr) ((int)(intptr_t)(ptr))

struct resource { u64 start, end; };
struct platform_device {
	struct resource mmio[2];
	bool has[2];
	bool reject_map;
	unsigned int maps;
};
struct mtk_soc_data {
	u64 caps;
	struct { unsigned int fq_dma_size, dma_size, desc_shift; } tx;
	struct { unsigned int dma_size, desc_shift; } rx;
};
struct mtk_eth {
	struct platform_device *dev;
	struct mtk_soc_data *soc;
	void *base, *sram_base;
	u64 phy_scratch_ring;
};

static unsigned char soc_mmio[0x80000];
static unsigned char dedicated_mmio[0x200000];

static struct platform_device *to_platform_device(struct platform_device *dev) { return dev; }
static struct resource *platform_get_resource(struct platform_device *pdev, int kind, int index)
{
	assert(kind == IORESOURCE_MEM && index >= 0 && index < 2);
	return pdev->has[index] ? &pdev->mmio[index] : NULL;
}
static u64 resource_size(const struct resource *resource)
{
	return resource->end - resource->start + 1;
}
static void *devm_ioremap_resource(struct platform_device *pdev, struct resource *res)
{
	assert(res == &pdev->mmio[1]);
	pdev->maps++;
	return pdev->reject_map ? (void *)(intptr_t)-EIO : dedicated_mmio;
}
static int dev_err_probe(struct platform_device *pdev, int error, const char *reason)
{
	assert(pdev && reason && strstr(reason, "descriptor SRAM"));
	return error;
}

#include "probe-sram.inc"

static void run(const char *profile, bool dedicated, unsigned int fq, unsigned int rx,
		unsigned int rx_shift, u64 span, u64 stock_size)
{
	const int index = dedicated ? 1 : 0;
	const u64 phys = 0x15100000;
	const u64 stock_start = dedicated ? 0x15400000 : phys;
	const u64 offset = dedicated ? 0 : MTK_ETH_SRAM_OFFSET;
	struct mtk_soc_data soc = {
		.caps = MTK_QDMA, .tx = { fq, 2048, 5 }, .rx = { rx, rx_shift },
	};
	struct platform_device dev = { .has = { true, true } };
	struct mtk_eth eth = { .dev = &dev, .soc = &soc, .base = soc_mmio };
	struct resource *res = &dev.mmio[index];
	unsigned int pass = 0;

	res->start = stock_start;
	const u64 sizes[] = { stock_size, offset + span, offset + span - 1, offset, 1 };
	const bool expected[] = { true, true, false, false, false };
	assert(sizeof(sizes)/sizeof(sizes[0]) == sizeof(expected)/sizeof(expected[0]));
	for (unsigned int i = 0; i < sizeof(sizes)/sizeof(sizes[0]); i++) {
		if (!sizes[i])
			continue;
		dev.maps = 0;
		eth.sram_base = NULL;
		eth.phy_scratch_ring = 0;
		res->end = stock_start + sizes[i] - 1;
		assert(fe_os_sram(&eth, phys, dedicated) == (expected[i] ? 0 : -EINVAL));
		if (expected[i]) {
			assert(eth.sram_base == (dedicated ? dedicated_mmio : soc_mmio + offset));
			assert(eth.phy_scratch_ring == stock_start + offset);
			assert(dev.maps == (unsigned int)dedicated);
		} else {
			assert(!eth.sram_base && !eth.phy_scratch_ring && dev.maps == 0);
		}
		pass++;
	}
	dev.has[index] = false;
	assert(fe_os_sram(&eth, phys, dedicated) == -EINVAL);
	assert(!eth.sram_base && !eth.phy_scratch_ring && dev.maps == 0);
	dev.has[index] = true;
	res->end = stock_start - 1;
	assert(fe_os_sram(&eth, phys, dedicated) == -EINVAL);
	assert(!eth.sram_base && !eth.phy_scratch_ring && dev.maps == 0);
	pass += 2;
	if (dedicated) {
		res->end = stock_start + stock_size - 1;
		dev.reject_map = true;
		assert(fe_os_sram(&eth, phys, dedicated) == -EIO);
		assert(!eth.sram_base && !eth.phy_scratch_ring && dev.maps == 1);
		pass++;
	}
	printf("%s: %u resource/publish checks passed\n", profile, pass);
}

int main(void)
{
	/* Formula in actual allocation code: [FQ][TX][normal PDMA RX].
	 * End offsets are independently hand-computed from the stock profiles.
	 * MT7987 lacks MTK_SRAM and never calls this function. */
	run("MT7981 NETSYS v2 shared", false, 2048, 512, 4, 0x22000, 0x80000);
	run("MT7986 NETSYS v2 shared", false, 2048, 1024, 4, 0x24000, 0x80000);
	run("MT7988 NETSYS v3 dedicated", true, 4096, 2048, 5, 0x40000, 0x200000);
}
