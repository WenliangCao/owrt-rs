/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef OWRT_FE_RX_H
#define OWRT_FE_RX_H

/* Only NAPI owns these cursors. The snapshot borrows live storage
 * until RX NAPI is disabled; it does not copy descriptor or payload bytes.
 */
struct fe_rx_config {
	const unsigned long *state;
	struct net_device *dev[MTK_MAX_DEVS];
	u32 rings;
	u32 schema;
	u32 stride_words;
	u32 length_mask;
	u32 length_shift;
	u32 csum_mask;
	u32 addr_mask;
	u32 pool_limit;
	struct mtk_rx_ring *ring[MTK_MAX_RX_RING_NUM];
};

struct fe_rx_packet {
	u32 foe;
	u32 flags; /* mode bits low, legacy DSA port at bits 10:8 */
};

enum {
	FE_RX_FOE = BIT(0), FE_RX_CSUM = BIT(1), FE_RX_LEARN = BIT(2),
	FE_RX_VTAG = BIT(3),
	FE_RX_LEGACY = 0, FE_RX_V1 = 1, FE_RX_V2 = 2, FE_RX_V3 = 3,
};

struct fe_rx_fast {
	void *dma;
	u8 **data;
	struct mtk_rx_ring *ring;
	struct net_device *dev[MTK_MAX_DEVS];
	const unsigned long *state;
	u32 length_mask;
	u32 csum_mask;
	u32 cap;
	u32 arm;
	u16 mask;
	u16 calc;
	u16 desc_shift;
	u16 length_shift;
};

struct fe_rx_item {
	void *data;
	union {
		u64 meta;
		u64 dma;
	};
};

bool fe_os_rx_begin(struct mtk_eth *eth, struct fe_rx_fast *fast);
void fe_os_rx_config(struct mtk_eth *eth, struct fe_rx_config *cfg);
void *fe_os_rx_frag_alloc(u32 size);
bool fe_os_rx_map(struct mtk_eth *eth, void *data, u32 len, u64 *dma);
void fe_os_rx_unmap(struct mtk_eth *eth, u64 dma, u32 len);
void fe_os_rx_frag_free(void *data);
void fe_os_rx_drop(struct net_device *dev);
u32 fe_os_rx_pool_batch(struct napi_struct *napi, struct mtk_eth *eth,
			struct mtk_rx_ring *ring, struct fe_rx_item *items,
			u32 count, bool *redirect);
struct sk_buff *fe_os_rx_skb(void *data, u32 size, u32 len);
u32 fe_os_rx_deliver(struct napi_struct *napi, struct mtk_eth *eth,
		     struct sk_buff *skb, struct net_device *dev, u32 mac,
		     struct fe_rx_packet packet);
void fe_os_rx_complete(struct mtk_eth *eth, u32 dirty, u32 done, u32 bytes, bool redirect);
u32 fe_rx_xdp_action(struct mtk_eth *eth, struct net_device *dev,
		      struct xdp_buff *xdp, struct bpf_prog *prog, u32 act);

int fe_os_rx_redirect(struct net_device *dev, struct xdp_buff *xdp,
		      struct bpf_prog *prog);
struct xdp_frame *fe_os_rx_frame(struct xdp_buff *xdp);
void fe_os_rx_bad_action(struct net_device *dev, struct bpf_prog *prog,
			 u32 act);
void fe_os_rx_exception(struct net_device *dev, struct bpf_prog *prog,
			u32 act);

#endif
