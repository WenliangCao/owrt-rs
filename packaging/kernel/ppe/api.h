/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef OWRT_PPE_API_H
#define OWRT_PPE_API_H

/* Keep the Ethernet and WED caller surface, not the C driver's private
 * lifetime, per-way counters, software hash tables or rate-limit array.
 */
struct mtk_ppe {
	void *rx; /* Published only while the engine is running. */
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

void owrt_ppe_receive(void *p, void *skb, u16 slot, u16 tick, u16 interval, void *storage);

static inline void owrt_ppe_rx(struct mtk_ppe *p, struct sk_buff *skb, u16 slot,
			       u16 tick, u16 interval)
{
	const u16 *pace;

	if (unlikely(!p || slot >= 16384))
		return;
	pace = smp_load_acquire(&p->rx);
	if (unlikely(!pace))
		return;
	if (interval && likely((u16)(tick - READ_ONCE(pace[slot])) < interval))
		return;
	owrt_ppe_receive(p, skb, slot, tick, interval, (void *)pace);
}

static inline void mtk_ppe_check_skb(struct mtk_ppe *p, struct sk_buff *skb, u16 hash)
{
	const u16 *pace;
	unsigned long now;

	if (unlikely(!p || hash >= 16384))
		return;
	pace = smp_load_acquire(&p->rx);
	if (unlikely(!pace))
		return;
	now = jiffies;
	if (likely((u16)((u32)now - READ_ONCE(pace[hash])) < HZ / 10))
		return;
	owrt_ppe_receive(p, skb, hash, (u16)now, HZ / 10, (void *)pace);
}
#endif
