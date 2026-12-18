// SPDX-License-Identifier: GPL-2.0-only
/* Linux DMA API, device tree and the mt76 callback ABI. */
#include <linux/dma-mapping.h>
#include <linux/mm.h>
#include <linux/of_address.h>
#include <linux/of_reserved_mem.h>
#include <linux/slab.h>
#include "../../mtk_wed.h"
#include "bridge.h"

static_assert(sizeof(dma_addr_t) == sizeof(u64));
static_assert(sizeof(struct mtk_wdma_desc) == 16);
static_assert(sizeof(struct mtk_wed_bm_desc) == 8);
static_assert(sizeof(dma_addr_t) <= sizeof(unsigned long));
static_assert(sizeof(struct wed_dma_region) == 32);
static_assert(MTK_WED_TX_QUEUES == 2 && MTK_WED_RX_QUEUES == 2);
static_assert(PAGE_SHIFT >= 12 && PAGE_SHIFT <= 16);

/* Values match Kind in platform.rs. */
enum {
	TX_BUF, RX_BUF, RRO_BUF, AMSDU, RRO, TX, RX, WDMA_RX, WDMA_TX, TX_FREE,
};

void wed_dma_config(struct mtk_wed_device *dev, struct wed_dma_config *out)
{
	out->nbuf = dev->wlan.nbuf;
	out->token_start = dev->wlan.token_start;
	out->rx_nbuf = dev->wlan.rx_nbuf;
	out->rx_npkt = dev->wlan.rx_npkt;
	out->rx_size = dev->wlan.rx_size;
}

static struct mtk_wed_ring *ring_ptr(struct mtk_wed_device *dev, u32 slot, u32 i)
{
	switch (slot) {
	case RRO: return &dev->rro.ring;
	case TX: return &dev->tx_ring[i];
	case RX: return &dev->rx_ring[i];
	case WDMA_RX: return &dev->rx_wdma[i];
	case WDMA_TX: return &dev->tx_wdma[i];
	case TX_FREE: return &dev->txfree_ring;
	default: return NULL;
	}
}

/* Copy only the fields owned by this driver. Debugfs can sample counts. */
void wed_dma_slot(struct mtk_wed_device *dev, u32 slot, u32 i,
		  struct wed_dma_region *r, bool store)
{
	struct mtk_wed_ring *ring = ring_ptr(dev, slot, i);

#define XFER(member, field) do { \
	if (store) \
		WRITE_ONCE(member, r->field); \
	else \
		r->field = READ_ONCE(member); \
} while (0)
#define AREA(x) do { \
	XFER((x).desc_phys, bus); \
	XFER((x).size, count); \
	XFER((x).desc, cpu); \
} while (0)
	if (ring) {
		XFER(ring->desc_size, stride);
		AREA(*ring);
	} else if (slot == TX_BUF) {
		r->stride = dev->hw->soc->tx_ring_desc_size;
		XFER(dev->tx_buf_ring.first, pages);
		AREA(dev->tx_buf_ring);
	} else if (slot == RX_BUF) {
		r->stride = sizeof(struct mtk_wed_bm_desc);
		AREA(dev->rx_buf_ring);
	} else if (slot == RRO_BUF) {
		r->stride = sizeof(struct mtk_wed_bm_desc);
		XFER(dev->hw_rro.first, pages);
		AREA(dev->hw_rro);
	} else if (slot == AMSDU) {
		XFER(dev->hw->wed_amsdu, pages);
	}
#undef AREA
#undef XFER
}

void wed_dma_bind(struct mtk_wed_device *dev, u32 slot, u32 i, u32 base,
		  void __iomem *regs)
{
	struct mtk_wed_ring *ring = ring_ptr(dev, slot, i);

	WRITE_ONCE(ring->reg_base, base);
	WRITE_ONCE(ring->wpdma, regs);
	if (slot == RX)
		WRITE_ONCE(ring->flags, ring->flags | MTK_WED_RING_CONFIGURED);
}

u32 wed_dma_read(void __iomem *regs, u32 offset)
{
	return readl(regs + offset);
}

void wed_dma_write(void __iomem *regs, u32 offset, u32 value)
{
	writel(value, regs + offset);
}

u32 wed_dma_page_size(void)
{
	return PAGE_SIZE;
}

int wed_dma_coherent(struct mtk_wed_device *dev, struct wed_dma_region *r)
{
	dma_addr_t addr;

	r->cpu = dma_alloc_coherent(dev->hw->dev, r->count * r->stride,
				    &addr, GFP_KERNEL);
	if (!r->cpu)
		return -ENOMEM;
	r->bus = addr;
	return 0;
}

void wed_dma_release_coherent(struct mtk_wed_device *dev, struct wed_dma_region *r)
{
	dma_free_coherent(dev->hw->dev, r->count * r->stride, r->cpu, r->bus);
}

/* A-MSDU hardware indexes one order-4 segment at a time. */
struct mtk_wed_amsdu *wed_dma_segments(u32 count)
{
	return kcalloc(count, sizeof(struct mtk_wed_amsdu), GFP_KERNEL);
}

void wed_dma_segments_free(struct mtk_wed_amsdu *table)
{
	kfree(table);
}

int wed_dma_map_segment(struct mtk_wed_device *dev, struct mtk_wed_amsdu *table,
			u32 i, u64 *addr)
{
	struct device *dma = dev->hw->dev;
	unsigned long p;
	dma_addr_t bus;

	p = __get_free_pages(GFP_KERNEL | __GFP_NOWARN | __GFP_ZERO |
			     __GFP_COMP | GFP_DMA32, 4);
	if (!p)
		return -ENOMEM;
	bus = dma_map_single(dma, (void *)p, PAGE_SIZE << 4, DMA_TO_DEVICE);
	if (dma_mapping_error(dma, bus)) {
		free_pages(p, 4);
		return -ENOMEM;
	}
	table[i].txd = (void *)p;
	table[i].txd_phy = bus;
	*addr = bus;
	return 0;
}

void wed_dma_unmap_segment(struct mtk_wed_device *dev, struct mtk_wed_amsdu *table, u32 i)
{
	dma_unmap_single(dev->hw->dev, table[i].txd_phy, PAGE_SIZE << 4, DMA_TO_DEVICE);
	free_pages((unsigned long)table[i].txd, 4);
}

/* These order-0 pages stay private to WED until unmap. Linux mm_types.h
 * permits the allocator's owner to reuse lru and private. Keep lru.next
 * untouched (PageTail and pfmemalloc) and never hand these pages to an skb
 * or page_pool. Descriptor contents are untrusted when reclaiming a mapping.
 */
int wed_dma_push(struct mtk_wed_device *dev, struct page **first, u64 *addr)
{
	struct device *dma = dev->hw->dev;
	struct page *p = alloc_page(GFP_KERNEL | GFP_DMA32);
	dma_addr_t bus;

	if (!p)
		return -ENOMEM;
	bus = dma_map_page(dma, p, 0, PAGE_SIZE, DMA_BIDIRECTIONAL);
	if (dma_mapping_error(dma, bus)) {
		__free_page(p);
		return -ENOMEM;
	}
	p->lru.prev = *first ? &(*first)->lru : NULL;
	set_page_private(p, bus);
	*first = p;
	*addr = bus;
	dma_sync_single_for_cpu(dma, bus, PAGE_SIZE, DMA_BIDIRECTIONAL);
	return 0;
}

void wed_dma_pop(struct mtk_wed_device *dev, struct page **first)
{
	struct page *p = *first;

	*first = p->lru.prev ? list_entry(p->lru.prev, struct page, lru) : NULL;
	dma_unmap_page(dev->hw->dev, page_private(p), PAGE_SIZE, DMA_BIDIRECTIONAL);
	p->lru.prev = NULL;
	set_page_private(p, 0);
	__free_page(p);
}

void wed_dma_sync(struct mtk_wed_device *dev, u64 addr)
{
	dma_sync_single_for_device(dev->hw->dev, addr, PAGE_SIZE, DMA_BIDIRECTIONAL);
}

u32 wed_dma_init_tx(struct mtk_wed_device *dev, struct page *page, u32 offset, u32 token)
{
	if (!dev->wlan.init_buf)
		return 0;
	return dev->wlan.init_buf(page_to_virt(page) + offset,
				  page_private(page) + offset, token);
}

int wed_dma_init_rx(struct mtk_wed_device *dev, u32 size)
{
	if (!dev->wlan.init_rx_buf || !dev->wlan.release_rx_buf)
		return -EINVAL;
	return (int)dev->wlan.init_rx_buf(dev, size);
}

void wed_dma_release_rx(struct mtk_wed_device *dev)
{
	dev->wlan.release_rx_buf(dev);
}

int wed_dma_dlm(struct mtk_wed_device *dev, u64 *start, u64 *bytes)
{
	struct device_node *node = dev->hw->node, *np;
	struct reserved_mem *rmem;
	int index;

	np = of_parse_phandle(node, "mediatek,wo-dlm", 0);
	if (np) {
		struct resource res;
		int err = of_address_to_resource(np, 0, &res);

		of_node_put(np);
		if (err < 0)
			return err;
		*start = res.start;
		*bytes = resource_size(&res);
		return 0;
	}

	index = of_property_match_string(node, "memory-region-names", "wo-dlm");
	if (index < 0)
		return index;
	np = of_parse_phandle(node, "memory-region", index);
	if (!np)
		return -ENODEV;
	rmem = of_reserved_mem_lookup(np);
	of_node_put(np);
	if (!rmem)
		return -ENODEV;
	*start = rmem->base;
	*bytes = rmem->size;
	return 0;
}

void wed_dma_set_dlm(struct mtk_wed_device *dev, u32 miod, u32 feedback)
{
	dev->rro.miod_phys = miod;
	dev->rro.fdbk_phys = feedback;
}
