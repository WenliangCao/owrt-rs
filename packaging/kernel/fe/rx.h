/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef OWRT_FE_RX_H
#define OWRT_FE_RX_H

/* Per-poll immutable capabilities, + packet metadata read after ownership. */
struct fe_rx_config {
	u32 rings;
	u32 max_macs;
	u32 schema;
};

struct fe_rx_slot {
	void *data;
	void *pool;
	u64 dma;
	u32 idx;
	u32 length;
	u32 capacity;
	u32 frag_size;
	u32 source;
	u32 foe;
	u32 dsa_port;
	u32 flags;
};

enum {
	FE_RX_GDM1 = 1, FE_RX_GDM2 = 2, FE_RX_GDM3 = 3,
	FE_RX_FOE = BIT(0), FE_RX_CSUM = BIT(1), FE_RX_LEARN = BIT(2),
	FE_RX_VTAG = BIT(3),
	FE_RX_V1 = 1, FE_RX_V2 = 2, FE_RX_V3 = 3,
};

struct fe_rx_buffer {
	void *data;
	u64 dma;
};

struct fe_rx_config fe_os_rx_config(struct mtk_eth *eth);
struct mtk_rx_ring *fe_os_rx_ring(struct mtk_eth *eth, u32 ring);
bool fe_os_rx_acquire(struct mtk_eth *eth, struct mtk_rx_ring *ring,
		     struct fe_rx_slot *slot);
struct net_device *fe_os_rx_dev(struct mtk_eth *eth, u32 mac);
bool fe_os_rx_pool_alloc(struct page_pool *pp, struct fe_rx_buffer *buf);
void *fe_os_rx_frag_alloc(u32 size);
bool fe_os_rx_map(struct mtk_eth *eth, void *data, u32 len, u64 *dma);
void fe_os_rx_unmap(struct mtk_eth *eth, u64 dma, u32 len);
void fe_os_rx_frag_free(void *data);
void fe_os_rx_drop(struct net_device *dev);
struct sk_buff *fe_os_rx_pool_ingest(struct mtk_eth *eth,
				    struct mtk_rx_ring *ring,
				    const struct fe_rx_slot *slot,
				    struct net_device *dev, bool *redirect);
struct sk_buff *fe_os_rx_skb(void *data, u32 size, u32 len);
u32 fe_os_rx_deliver(struct napi_struct *napi, struct mtk_eth *eth,
		     struct sk_buff *skb, struct net_device *dev, u32 mac,
		     const struct fe_rx_slot *slot);
void fe_os_rx_commit(struct mtk_eth *eth, struct mtk_rx_ring *ring,
		     const struct fe_rx_slot *slot,
		     const struct fe_rx_buffer *replacement);
void fe_os_rx_publish(struct mtk_eth *eth, u32 dirty);
void fe_os_rx_finish(struct mtk_eth *eth, u32 done, u32 bytes, bool redirect);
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
