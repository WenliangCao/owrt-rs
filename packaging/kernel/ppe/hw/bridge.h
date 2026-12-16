/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef MTK_PPE_RS_HW_BRIDGE_H
#define MTK_PPE_RS_HW_BRIDGE_H

#include "../../mtk_eth_soc.h"

extern const struct rhashtable_params mtk_flow_l2_ht_params;
void ppe_rs_cache_clear(struct mtk_ppe *ppe);
struct mtk_foe_accounting *ppe_rs_acct_data(struct mtk_ppe *ppe, u16 index);
void mtk_ppe_debugfs_remove(struct mtk_ppe *ppe);
int ppe_hw_ready(struct mtk_eth *eth);

struct ppe_layout {
	u16 stride;
	u8 version, ways;
	bool accounting, mt7621;
};

struct ppe_tables {
	void *foe;
	u64 foe_dma, mib_dma;
};

struct ppe_mib_state {
	u8 version;
	bool pending;
};

struct mtk_ppe *ppe_hw_new(struct mtk_eth *eth, void __iomem *base);
struct mtk_ppe *ppe_hw_at(struct mtk_eth *eth, unsigned int index, bool take);
struct ppe_layout ppe_hw_layout(struct mtk_ppe *ppe);
int ppe_hw_l2_init(struct mtk_ppe *ppe);
void ppe_hw_l2_destroy(struct mtk_ppe *ppe);
bool ppe_hw_alloc_dma(struct mtk_ppe *ppe, bool mib, size_t bytes);
bool ppe_hw_alloc_sw(struct mtk_ppe *ppe, bool accounting, size_t count);
void ppe_hw_free_dma(struct mtk_ppe *ppe, bool mib, size_t bytes);
void ppe_hw_free_sw(struct mtk_ppe *ppe);
void ppe_hw_tables(struct mtk_ppe *ppe, struct ppe_tables *tables);
void ppe_hw_set_running(struct mtk_ppe *ppe, bool running);
bool ppe_hw_active(struct mtk_ppe *ppe);
void ppe_hw_set_active(struct mtk_ppe *ppe, bool active);
bool ppe_hw_mib_pending(struct mtk_ppe *ppe);
void ppe_hw_quarantine(struct mtk_ppe *ppe);
void ppe_hw_sleep(unsigned long min, unsigned long max);
u32 ppe_hw_read(struct mtk_ppe *ppe, unsigned int reg);
void ppe_hw_write(struct mtk_ppe *ppe, unsigned int reg, u32 val);
int ppe_hw_wait(struct mtk_ppe *ppe, unsigned int reg, u32 mask, bool atomic);
struct mtk_foe_accounting *ppe_hw_account(struct mtk_ppe *ppe, u16 index,
					  struct ppe_mib_state *state);
void ppe_hw_pending(struct mtk_ppe *ppe, bool pending);
#endif
