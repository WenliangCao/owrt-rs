/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef OWRT_FE_RX_H
#define OWRT_FE_RX_H

/* Only NAPI owns these cursors. The snapshot borrows live storage
 * until RX NAPI is disabled; it does not copy descriptor or payload bytes.
 */
struct fe_rx_ring_view {
	struct mtk_rx_ring *ring;
	u32 *desc;
	u8 **data;
	struct page_pool *pool;
	u16 *cursor;
	u32 mask;
	u32 capacity;
	u32 frag_size;
	u32 arm;
};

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
	struct fe_rx_ring_view ring[MTK_MAX_RX_RING_NUM];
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

struct fe_rx_buffer {
	void *data;
	u64 dma;
};

void fe_os_rx_config(struct mtk_eth *eth, struct fe_rx_config *cfg);
struct fe_rx_buffer fe_os_rx_pool_alloc(struct page_pool *pp);
void *fe_os_rx_frag_alloc(u32 size);
bool fe_os_rx_map(struct mtk_eth *eth, void *data, u32 len, u64 *dma);
void fe_os_rx_unmap(struct mtk_eth *eth, u64 dma, u32 len);
void fe_os_rx_frag_free(void *data);
void fe_os_rx_drop(struct net_device *dev);
struct sk_buff *fe_os_rx_pool_ingest(struct mtk_eth *eth,
				    struct mtk_rx_ring *ring,
				    void *data, u32 length,
				    struct net_device *dev, bool *redirect);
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
