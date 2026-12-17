/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef WED_DMA_FIXTURE_H
#define WED_DMA_FIXTURE_H

/* Task numbers and bindings are shared with the Rust wrapper. */
enum task { TX_POOL, AMSDU_POOL, RRO_RING, RX_POOL, IDLE, TX_SETUP, RX_SETUP,
	    FREE_SETUP, RESET, DROP_RX, DROP_ALL, HAS_RX };
int exercise(struct mtk_wed_device *d, u32 op, u32 i, void __iomem *regs, bool reset);
u32 fixture_version(struct mtk_wed_device *d);
bool fixture_hw_rro(struct mtk_wed_device *d);
u32 fixture_nrx(void);
void record(u32 space, u32 offset, u32 value);

#endif
