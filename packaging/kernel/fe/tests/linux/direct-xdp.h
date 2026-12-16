/* SPDX-License-Identifier: GPL-2.0-only */
/* Optional direct-payload extension. Run actual XDP dispatch and receive
 * callbacks on synthetic NAPI frames; these native fixture programs are not
 * loaded from eBPF and do not test BPF verifier policies.
 */
#ifndef FE_DIRECT_XDP
#error include only in the separately enabled virt XDP test fixture
#endif

enum fe_xdp_mode {
	FE_XDP_ADJUST, FE_XDP_META, FE_XDP_DROP, FE_XDP_ABORT,
	FE_XDP_INVALID, FE_XDP_RUNT, FE_XDP_TAIL,
};

static unsigned int xdp_direct_prog(const void *ctx, const struct bpf_insn *insn)
{
	struct xdp_buff *x = (struct xdp_buff *)ctx;
	const u32 length = ETH_HLEN + DIRECT_PAYLOAD_SIZE;

	if (x->data_end - x->data != length || x->data_meta != x->data + 1)
		return XDP_ABORTED;
	switch (insn[0].imm) {
	case FE_XDP_ADJUST:
		/* Preserve type/header, remove four payload bytes at each end. */
		memmove(x->data + 4, x->data, ETH_HLEN);
		x->data += 4;
		x->data_end -= 4;
		return XDP_PASS;
	case FE_XDP_META:
		if (x->data - x->data_hard_start < 8)
			return XDP_ABORTED;
		x->data_meta = x->data - 8;
		memset(x->data_meta, 0x6d, 8);
		return XDP_PASS;
	case FE_XDP_DROP:
		return XDP_DROP;
	case FE_XDP_ABORT:
		return XDP_ABORTED;
	case FE_XDP_INVALID:
		return U32_MAX;
	case FE_XDP_RUNT:
		x->data_end = x->data + ETH_HLEN - 1;
		return XDP_PASS;
	case FE_XDP_TAIL:
		/* Still inside the page, but outside XDP's valid payload envelope
		 * (the suffix is reserved for struct skb_shared_info). Never write
		 * or read bytes at the invalid endpoint.
		 */
		x->data_end = xdp_data_hard_end(x) + 1;
		return XDP_PASS;
	default:
		return XDP_ABORTED;
	}
}

static int xdp_direct_receive(struct mtk_eth *eth, struct bpf_prog *prog,
			       u32 mac, enum fe_xdp_mode mode)
{
	struct mtk_rx_ring *r = &eth->rx_ring[0];
	u32 index = NEXT_DESP_IDX(r->calc_idx, r->dma_size);
	int n;

	/* No other thread can dispatch this isolated synthetic program. */
	prog->insnsi[0].imm = mode;
	payload_rx_complete_port(eth, index, ETH_HLEN + DIRECT_PAYLOAD_SIZE, mac);
	local_bh_disable();
	n = fe_direct_rx(eth, 1);
	local_bh_enable();
	return n;
}

static struct sk_buff *xdp_direct_take(struct mtk_eth *eth)
{
	struct napi_struct *napi = &eth->rx_napi;
	struct sk_buff *skb;

	if (list_empty(&napi->rx_list))
		return NULL;
	skb = list_first_entry(&napi->rx_list, struct sk_buff, list);
	list_del_init(&skb->list);
	--napi->rx_count;
	return skb;
}

static int __init fe_xdp_direct(struct device *dma)
{
	const struct mtk_soc_data soc = {
		.reg_map = &payload_regs, .version = 2,
		.tx = { .desc_shift = 5, .dma_size = 128, .dma_max_len = 2048 },
		.rx = { .desc_shift = 4, .dma_size = 16, .dma_max_len = 0x3fff,
			.dma_len_offset = 16, .dma_l4_valid = RX_DMA_L4_VALID_V2 },
	};
	struct mtk_eth *eth = kzalloc(sizeof(*eth), GFP_KERNEL);
	struct net_device *dev[2] = {};
	struct mtk_hw_stats *stats = kcalloc(2, sizeof(*stats), GFP_KERNEL);
	struct bpf_prog *prog = NULL;
	struct sk_buff *skb = NULL;
	void *mmio = vzalloc(0x10000);
	u32 digest = 0;
	unsigned int i, pass_cases = 0, drop_cases = 0, malformed_cases = 0;
	unsigned int other_delivered = 0, other_drops = 0;
	int result = -ENOMEM;
	bool started = false, napi_added = false, attached = false;

#define XCHECK(expr) do { if (unlikely(!(expr))) { 	pr_err("fe-xdp-direct: assertion failed at line %d\n", __LINE__); 	result = -EIO; goto cleanup; } } while (0)
	if (!eth || !stats || !mmio)
		goto cleanup;
	eth->soc = &soc;
	eth->base = (void __iomem *)mmio;
	eth->dev = dma;
	eth->dma_dev = dma;
	eth->ip_align = NET_IP_ALIGN;
	spin_lock_init(&eth->page_lock);
	for (i = 0; i < ARRAY_SIZE(dev); ++i) {
		struct mtk_mac *mac;

		dev[i] = alloc_etherdev(sizeof(*mac));
		if (!dev[i])
			goto cleanup;
		dev_init_scheduler(dev[i]);
		eth_hw_addr_random(dev[i]);
		dev[i]->features &= ~NETIF_F_GRO;
		mac = netdev_priv(dev[i]);
		mac->id = i;
		mac->hw = eth;
		mac->hw_stats = &stats[i];
		eth->netdev[i] = dev[i];
		eth->mac[i] = mac;
		spin_lock_init(&stats[i].stats_lock);
		u64_stats_init(&stats[i].syncp);
	}
#ifdef OWRT_RUST_FE
	eth->fe_active = BIT(0) | BIT(1);
#endif
	eth->dummy_dev = dev[0];
	netif_napi_add(dev[0], &eth->rx_napi, payload_napi);
	napi_added = true;
	INIT_WORK(&eth->rx_dim.work, payload_no_work);
	INIT_WORK(&eth->tx_dim.work, payload_no_work);
	eth->rx_dim.state = DIM_MEASURE_IN_PROGRESS;
	eth->tx_dim.state = DIM_MEASURE_IN_PROGRESS;

	prog = bpf_prog_alloc(bpf_prog_size(1), GFP_KERNEL);
	if (!prog)
		goto cleanup;
	prog->type = BPF_PROG_TYPE_XDP;
	prog->bpf_func = xdp_direct_prog;
	payload_attach(eth, eth->mac[0], prog);
	attached = true;
	result = fe_direct_start_dma(eth);
	if (result)
		goto cleanup;
	started = true;
	XCHECK(eth->rx_ring[0].page_pool);
	XCHECK(page_pool_get_dma_dir(eth->rx_ring[0].page_pool) == DMA_BIDIRECTIONAL);

	XCHECK(xdp_direct_receive(eth, prog, 0, FE_XDP_ADJUST) == 1);
	skb = xdp_direct_take(eth);
	XCHECK(skb && skb->dev == dev[0] && skb->protocol == htons(DIRECT_TYPE));
	XCHECK(skb->len == DIRECT_PAYLOAD_SIZE - 8 && skb->data[0] == (4 ^ 0xa5));
	digest = jhash(skb->data, skb->len, digest);
	kfree_skb(skb);
	skb = NULL;
	++pass_cases;

	XCHECK(xdp_direct_receive(eth, prog, 0, FE_XDP_META) == 1);
	skb = xdp_direct_take(eth);
	XCHECK(skb && skb->dev == dev[0] && skb->protocol == htons(DIRECT_TYPE));
	XCHECK(skb->len == DIRECT_PAYLOAD_SIZE && skb_headroom(skb) >= ETH_HLEN + 8);
	/* Original FE preserves headroom bytes, but exposes no metadata
	 * length on the passed skb. The Rust implementation must match it.
	 */
	XCHECK(skb_metadata_len(skb) == 0);
	for (i = 0; i < 8; ++i)
		XCHECK(skb->data[-(int)(ETH_HLEN + 8) + (int)i] == 0x6d);
	digest = jhash(skb->data, skb->len, digest);
	kfree_skb(skb);
	skb = NULL;
	++pass_cases;

	for (i = FE_XDP_DROP; i <= FE_XDP_INVALID; ++i) {
		XCHECK(xdp_direct_receive(eth, prog, 0, i) == 1);
		XCHECK(list_empty(&eth->rx_napi.rx_list));
		++drop_cases;
	}
	XCHECK(stats[0].xdp_stats.rx_xdp_pass == pass_cases);
	XCHECK(stats[0].xdp_stats.rx_xdp_drop == drop_cases);

	/* Stock attaches one program globally. The Rust candidate isolates
	 * attachment by ingress MAC while sharing a bidirectional pool.
	 */
	XCHECK(xdp_direct_receive(eth, prog, 1, FE_XDP_DROP) == 1);
	skb = xdp_direct_take(eth);
	other_delivered = skb != NULL;
	other_drops = stats[1].xdp_stats.rx_xdp_drop;
#ifdef OWRT_RUST_FE
	XCHECK(skb && skb->dev == dev[1] && skb->len == DIRECT_PAYLOAD_SIZE && !other_drops);
	kfree_skb(skb);
	skb = NULL;

	/* Negative controls only in the guarded candidate: the stock skb_put
	 * precondition does not admit out-of-envelope PASS. Ordinary inputs
	 * and the common digest therefore stay the same between arms.
	 */
	for (i = FE_XDP_RUNT; i <= FE_XDP_TAIL; ++i) {
		XCHECK(xdp_direct_receive(eth, prog, 0, i) == 1);
		XCHECK(list_empty(&eth->rx_napi.rx_list));
		++malformed_cases;
	}
	XCHECK(dev[0]->stats.rx_dropped == malformed_cases);
#else
	XCHECK(!skb && other_drops == 1);
#endif
	XCHECK(list_empty(&eth->rx_napi.rx_list));
	result = 0;
cleanup:
	kfree_skb(skb);
	if (napi_added) {
		while ((skb = xdp_direct_take(eth)))
			kfree_skb(skb);
	}
	if (attached) {
		payload_attach(eth, eth->mac[0], NULL);
		synchronize_rcu();
	}
	if (prog)
		bpf_prog_free(prog);
	if (started) {
		mtk_w32(eth, 0, DIRECT_PD_CTRL);
		fe_direct_free(eth);
		if (eth->rx_ring[0].data || eth->tx_ring.buf)
			result = -EUCLEAN;
	}
	if (napi_added) {
		cancel_work_sync(&eth->rx_dim.work);
		cancel_work_sync(&eth->tx_dim.work);
		netif_napi_del(&eth->rx_napi);
	}
	for (i = 0; i < ARRAY_SIZE(dev); ++i)
		if (dev[i])
			free_netdev(dev[i]);
	kfree(stats);
	vfree(mmio);
	kfree(eth);
	pr_info("fe-xdp-direct: status=%d pass=%u drop=%u other_delivered=%u other_drops=%u malformed=%u digest=%08x\n",
		result, pass_cases, drop_cases, other_delivered, other_drops, malformed_cases, digest);
	return result;
}
