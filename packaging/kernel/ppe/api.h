/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef OWRT_PPE_API_H
#define OWRT_PPE_API_H

/* Keep the Ethernet and WED caller surface, not the C driver's private
 * lifetime, per-way counters, software hash tables or rate-limit array.
 */
struct mtk_ppe {
	struct mtk_eth *eth;
	struct device *dev;
	void __iomem *base;
	void *foe_table;
};

struct mtk_ppe *mtk_ppe_init(struct mtk_eth *eth, void __iomem *base, int index);
void mtk_ppe_deinit(struct mtk_eth *eth);
void mtk_ppe_update_mtu(struct mtk_ppe *p, int mtu);
void mtk_ppe_start(struct mtk_ppe *p);
int mtk_ppe_stop(struct mtk_ppe *p);
int mtk_ppe_prepare_reset(struct mtk_ppe *p);
bool mtk_ppe_running(struct mtk_ppe *p);
void __mtk_ppe_check_skb(struct mtk_ppe *p, struct sk_buff *skb, u16 hash);

static inline void mtk_ppe_check_skb(struct mtk_ppe *p, struct sk_buff *skb, u16 hash)
{
	if (p && hash < MTK_PPE_ENTRIES)
		__mtk_ppe_check_skb(p, skb, hash);
}
#endif
