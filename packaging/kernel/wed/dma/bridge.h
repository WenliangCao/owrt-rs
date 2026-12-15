/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef WED_RS_DMA_H
#define WED_RS_DMA_H

/* Private ABI. The hardware-facing structures stay in mtk_wed.h. */
struct wed_dma_region {
	void *cpu;
	u64 bus;
	void *pages;
	u32 count;
	u32 stride;
};

struct wed_dma_config {
	u32 nbuf, token_start, rx_nbuf, rx_npkt, rx_size;
};

void wed_dma_config(struct mtk_wed_device *dev, struct wed_dma_config *out);
void wed_dma_slot(struct mtk_wed_device *dev, u32 slot, u32 i,
		  struct wed_dma_region *r, bool store);
void wed_dma_bind(struct mtk_wed_device *dev, u32 slot, u32 i, u32 base,
		  void __iomem *regs);
u32 wed_dma_read(void __iomem *regs, u32 offset);
void wed_dma_write(void __iomem *regs, u32 offset, u32 value);
u32 wed_dma_page_size(void);
int wed_dma_coherent(struct mtk_wed_device *dev, struct wed_dma_region *r);
void wed_dma_release_coherent(struct mtk_wed_device *dev, struct wed_dma_region *r);
struct mtk_wed_amsdu *wed_dma_segments(u32 count);
void wed_dma_segments_free(struct mtk_wed_amsdu *table);
int wed_dma_map_segment(struct mtk_wed_device *dev, struct mtk_wed_amsdu *table,
			u32 i, u64 *addr);
void wed_dma_unmap_segment(struct mtk_wed_device *dev, struct mtk_wed_amsdu *table, u32 i);
int wed_dma_push(struct mtk_wed_device *dev, struct page **first, u64 *addr);
void wed_dma_pop(struct mtk_wed_device *dev, struct page **first);
void wed_dma_sync(struct mtk_wed_device *dev, u64 addr);
u32 wed_dma_init_tx(struct mtk_wed_device *dev, struct page *page, u32 offset, u32 token);
int wed_dma_init_rx(struct mtk_wed_device *dev, u32 size);
void wed_dma_release_rx(struct mtk_wed_device *dev);
int wed_dma_dlm(struct mtk_wed_device *dev, u64 *start, u64 *bytes);
void wed_dma_set_dlm(struct mtk_wed_device *dev, u32 miod, u32 feedback);

#endif
