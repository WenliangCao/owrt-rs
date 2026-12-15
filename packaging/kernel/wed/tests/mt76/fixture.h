// SPDX-License-Identifier: GPL-2.0-only
/* Extracted mt76 RX code sees the same fake device on host and ARM64 virt. */
#include "types.h"

struct mtk_wed_device {
	struct { bool hw_rro; u16 ax_rx_ring_size; u32 rx_nbuf, rx_npkt; } wlan;
	struct { struct mtk_wed_bm_desc *desc; } rx_buf_ring;
	u8 version;
	bool active;
};
struct mt76_dev {
	struct { struct mtk_wed_device wed; void *regs; struct mt76_queue *wed_queues; } mmio;
	struct mt76_queue q_rx[__MT_RXQ_MAX];
	struct {
#ifdef __KERNEL__
		void (*rx_skb)(void *, int, struct sk_buff *, u32 *);
		void (*rx_rro_ind_process)(void *, void *);
		bool (*rx_check)(void *, void *, int);
#endif
		int (*rx_rro_add_msdu_page)(void *, void *, dma_addr_t, void *);
	} *drv;
	struct idr rx_token;
	struct list_head rxwi_cache;
	spinlock_t rx_token_lock, wed_lock;
	u16 rx_token_size;
	u32 rev;
	struct device *dev, *dma_dev;
#ifdef __KERNEL__
	struct napi_struct napi[__MT_RXQ_MAX], tx_napi;
	struct net_device *napi_dev, *tx_napi_dev;
#endif
};
#ifndef __KERNEL__
struct mt7915_dev {
	struct mt76_dev mt76;
	struct { struct { u8 band_idx; } *mt76; } phy;
	bool dbdc_support;
};
#endif

#define mt76_wed_to_dev(wed_ptr) container_of(wed_ptr, struct mt76_dev, mmio.wed)
#define mt76_dma_kick_queue(dev, q) ((void)0)
#define mtk_wed_device_active(w) ((w)->active)
struct airoha_npu_tx_dma_desc { u32 unused; };
struct airoha_npu_rx_dma_desc { u32 unused; };
#define mt76_dma_queue_magic_cnt_init(dev, q) ((void)0)
#define mt76_npu_queue_setup(dev, q) ((void)0)
#define mt76_dma_queue_reset(dev, q, reset) ((void)0)
#define mt76_dma_sync_idx(dev, q) do { (q)->head = (q)->tail = 0; } while (0)
#define mt76_npu_fill_rx_queue(dev, q) ((void)0)
#define mt76_dma_tx_cleanup(dev, q, flush) BUG()
#define mt76_free_pending_txwi(dev) ((void)0)
