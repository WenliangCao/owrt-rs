/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef OWRT_FE_TX_H
#define OWRT_FE_TX_H
struct fe_tx_ring {
	void *base, *pdma, *buffers;
	u64 physical;
	u32 size, shift, max_len, len_shift, version;
	u32 qdma, address64, ctx, crx, drx, threshold;
};

struct fe_tx_packet {
	void *next, *children;
	u32 head, count, queue, flags, vlan, len;
};

struct fe_tx_begin {
	struct mtk_eth *eth;
	void *base;
	struct mtk_tx_buf *buffers;
	void *next_free;
	void *last_free;
	u32 physical;
	u32 size;
	u32 max_len;
	u32 ctx;
	u32 queue;
	u32 head;
	u32 len;
	u32 flags;
	u16 shift;
	u16 len_shift;
	u8 version;
	u8 mac;
	u8 bits;
	u8 pad;
};

struct fe_tx_map {
	u64 addr;
	u32 ok;
};

struct fe_tx_poll {
	void *base;
	struct mtk_tx_buf *buffers;
	u32 physical;
	u32 size;
	u32 shift;
	u32 qdma;
	u32 producer;
	u32 cursor;
	u32 threshold;
	u32 pad;
};

enum {
	FE_TX_GSO = BIT(0), FE_TX_FRAGLIST = BIT(1),
	FE_TX_TCP4 = BIT(2), FE_TX_TCP6 = BIT(3),
	FE_TX_CSUM = BIT(4), FE_TX_VLAN = BIT(5),
	FE_TX_ENCAP = BIT(6),
	FE_TX_BEGIN_LINEAR = BIT(0),
	FE_TX_BEGIN_ADDR64 = BIT(1),
	FE_TX_BEGIN_DSA = BIT(2),
};

bool fe_os_tx_xmit_begin(struct net_device *dev, struct sk_buff *skb,
			 struct fe_tx_begin *out);
struct fe_tx_map fe_os_tx_map_linear(struct mtk_eth *eth, struct sk_buff *skb, u32 len);
bool fe_os_tx_linear_commit(struct mtk_eth *eth, struct net_device *dev,
			    struct sk_buff *skb, u32 queue, u32 len,
			    void *next_desc, u32 next_phys, u32 ctx_reg);
void fe_os_tx_poll_begin(struct mtk_eth *eth, struct fe_tx_poll *out);
struct fe_tx_reclaim_item {
	struct sk_buff *skb;
	u64 addr;
	u32 len;
	u32 mac;
};

struct fe_tx_bql_state {
	struct netdev_queue *queue;
	u32 bql_pkts;
	u32 bql_bytes;
	u32 total_pkts;
	u32 total_bytes;
};

struct fe_tx_completion {
	struct netdev_queue *queue;
	u32 bytes;
};
struct fe_tx_completion fe_os_tx_reclaim_skb(struct mtk_eth *eth,
					     struct sk_buff *skb,
					     u32 mac, u64 addr, u32 len);
void fe_os_tx_reclaim_skb_batch(struct mtk_eth *eth,
				const struct fe_tx_reclaim_item *items,
				u32 count, struct fe_tx_bql_state *state);
u32 fe_os_tx_reclaim_finish_qdma(struct mtk_eth *eth,
				 const struct fe_tx_reclaim_item *items,
				 u32 count, void *last_free, u32 cursor,
				 u32 reclaimed, struct fe_tx_bql_state *state);
u32 fe_os_tx_poll_end_qdma(struct mtk_eth *eth, void *last_free,
			   struct netdev_queue *bql_queue, u32 cursor,
			   u32 reclaimed, u32 bql_pkts, u32 bql_bytes,
			   u64 total_pkts_bytes);
u32 fe_os_tx_poll_end_pdma(struct mtk_eth *eth, void *last_free,
			   struct netdev_queue *bql_queue, u32 cursor,
			   u32 reclaimed, u32 bql_pkts, u32 bql_bytes,
			   u64 total_pkts_bytes);
void fe_os_tx_ring(struct mtk_eth *eth, struct fe_tx_ring *out);
void fe_os_tx_packet(struct sk_buff *skb, struct fe_tx_packet *p);
void fe_os_tx_dev(struct net_device *dev, struct mtk_eth **eth,
		  u32 *id, u32 *dsa, u32 *queues);
u32 fe_os_tx_frag_size(struct sk_buff *skb, u32 i);
void fe_os_tx_lock(struct mtk_eth *eth);
void fe_os_tx_unlock(struct mtk_eth *eth);
bool fe_os_tx_active(struct mtk_eth *eth, u32 mac);
u32 fe_os_tx_space(struct mtk_eth *eth);
void fe_os_tx_stop(struct net_device *dev);
bool fe_os_tx_vlan_needs_push(struct sk_buff *skb);
struct sk_buff *fe_os_tx_vlan_push(struct sk_buff *skb);
void fe_os_tx_drop(struct net_device *dev, struct sk_buff *skb);
u32 fe_os_tx_tcp_headers(struct sk_buff *skb);
u32 fe_os_tx_page_len(struct sk_buff *skb);
u32 fe_os_tx_gso_size(struct sk_buff *skb);
bool fe_os_tx_mss(struct sk_buff *skb);
bool fe_os_tx_segment(struct net_device *dev, struct sk_buff **skb);
bool fe_os_tx_linearize(struct sk_buff *skb);
void fe_os_tx_unlink(struct sk_buff *skb);
u32 fe_os_tx_queue(struct sk_buff *skb);
void fe_os_tx_full_log(struct mtk_eth *eth, struct net_device *dev);
void fe_os_tx_gso_log(struct mtk_eth *eth, struct net_device *dev);
void *fe_os_tx_next(struct mtk_eth *eth);
void *fe_os_tx_last(struct mtk_eth *eth);
void fe_os_tx_release_map(struct mtk_eth *eth, u64 address, u32 length);
void fe_os_tx_return_skb(struct sk_buff *skb, bool napi);
void fe_os_tx_return_xdp(struct xdp_frame *frame, struct xdp_frame_bulk *bq);
bool fe_os_tx_map_skb(struct mtk_eth *eth, struct sk_buff *skb, int frag,
		      int offset, u32 len, u64 *address);
void fe_os_tx_publish(struct mtk_eth *eth, void *next, u32 count);
bool fe_os_tx_sent(struct net_device *dev, struct sk_buff *skb, u32 queue, u32 len);
bool fe_os_tx_rewrite_head(struct sk_buff *skb, struct sk_buff *cur,
			   u32 header, bool v4);
void fe_os_tx_rewrite_length(struct sk_buff *skb, bool v4);
u32 fe_os_tx_xdp_count(struct xdp_frame *f);
u32 fe_os_tx_xdp_size(struct xdp_frame *f, int frag);
bool fe_os_tx_map_xdp(struct mtk_eth *eth, struct xdp_frame *f, int frag,
		      u32 len, bool new_map, u64 *address);
void fe_os_tx_xdp_stats(struct net_device *dev, int done, int failed);
void fe_os_tx_bulk_init(struct xdp_frame_bulk *b);
void fe_os_tx_bulk_flush(struct xdp_frame_bulk *b);
void fe_os_tx_bql(struct netdev_queue *q, u32 count, u32 bytes);
struct net_device *fe_os_tx_netdev(struct mtk_eth *eth, u32 index);
void fe_os_tx_wake(struct net_device *dev);

#endif
