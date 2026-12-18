// SPDX-License-Identifier: GPL-2.0-only
/* QEMU only. Two registered Ethernet devices per implementation, never
 * brought up. Exercise the real nf_flow_table producer, device lookup,
 * callback dispatch, direction cookies and action lifetimes. */
#include "lab.h"
#include "mtk_eth_soc.h"
#include "nf_producer.h"

#define CHECK(expr) do { if (!(expr)) { \
	pr_err("PPE-LAB NF fail side=%d case=%d line=%d: %s\n", side, iter, \
	       __LINE__, #expr); return -EINVAL; } } while (0)

static const struct nf_flowtable_type v4 = { .action = nf_flow_rule_route_ipv4 };
static const struct nf_flowtable_type v6 = { .action = nf_flow_rule_route_ipv6 };
static struct nf_flowtable tables[2];
static struct nf_flowtable *ft;
static struct nf_conn ct;
static struct flow_offload flow;
static struct net_device_ops ops[2];
static int side, iter;

static netdev_tx_t no_tx(struct sk_buff *skb, struct net_device *dev)
{
	dev_kfree_skb_any(skb);
	return NETDEV_TX_OK;
}

static int setup(struct net_device *dev, enum flow_block_command cmd)
{
	struct netlink_ext_ack ack = {};
	struct flow_block_offload bo;
	int rc;

	rtnl_lock();
	rc = nf_flow_table_offload_cmd(&bo, ft, dev, cmd, &ack);
	if (!rc)
		rc = nf_flow_table_block_setup(ft, &bo, cmd);
	rtnl_unlock();
	return rc;
}

static void pair(struct lab *l, bool ipv6, int nat, int tags, int proto)
{
	struct flow_offload_tuple *a = &flow.tuplehash[0].tuple;
	struct flow_offload_tuple *b = &flow.tuplehash[1].tuple;
	int i;

	memset(&flow, 0, sizeof(flow));
	flow.ct = &ct;
	set_bit(NF_FLOW_HW_BIDIRECTIONAL, &flow.flags);
	if (nat & 1)
		set_bit(NF_FLOW_SNAT, &flow.flags);
	if (nat & 2)
		set_bit(NF_FLOW_DNAT, &flow.flags);
	ft->type = ipv6 ? &v6 : &v4;
	for (i = 0; i < 2; i++) {
		struct flow_offload_tuple *t = &flow.tuplehash[i].tuple;

		t->dir = i;
		t->l3proto = ipv6 ? AF_INET6 : AF_INET;
		t->l4proto = proto;
		t->iifidx = l->dev[i]->ifindex;
		t->xmit_type = FLOW_OFFLOAD_XMIT_DIRECT;
		t->out.ifidx = t->out.hw_ifidx = l->dev[!i]->ifindex;
		ether_addr_copy(t->out.h_source, l->dev[!i]->dev_addr);
		ether_addr_copy(t->out.h_dest, l->dev[i]->dev_addr);
	}
	if (ipv6) {
		a->src_v6.s6_addr32[0] = a->dst_v6.s6_addr32[0] = htonl(0x20010db8);
		a->src_v6.s6_addr32[3] = htonl(1000 + iter);
		a->dst_v6.s6_addr32[3] = htonl(500);
		b->src_v6 = a->dst_v6;
		b->dst_v6 = a->src_v6;
	} else {
		a->src_v4.s_addr = htonl(0x0a000001 + iter);
		a->dst_v4.s_addr = htonl(0xc0000201);
		b->src_v4.s_addr = nat & 2 ? htonl(0x0a0a0001) : a->dst_v4.s_addr;
		b->dst_v4.s_addr = nat & 1 ? htonl(0xc6336407) : a->src_v4.s_addr;
	}
	a->src_port = htons(10000 + iter);
	a->dst_port = htons(443);
	b->src_port = nat & 2 ? htons(8443) : a->dst_port;
	b->dst_port = nat & 1 ? htons(20000 + iter) : a->src_port;
	if (tags) {
		a->encap_num = 1;
		a->encap[0].proto = htons(ETH_P_8021Q);
		a->encap[0].id = 33;
		b->encap_num = tags == 1 ? 1 : 2;
		b->encap[0].proto = htons(tags == 3 ? ETH_P_PPP_SES : ETH_P_8021Q);
		b->encap[0].id = 77;
		b->encap[1].proto = htons(ETH_P_8021Q);
		b->encap[1].id = 99;
	}
}

static u16 learn(struct lab *l, int dir, struct sk_buff *skb)
{
	const struct flow_offload_tuple *t = &flow.tuplehash[dir].tuple;
	struct mtk_foe_entry e = { .ib1 = BIT(28) };
	u16 id;

	if (t->l4proto == IPPROTO_UDP)
		e.ib1 |= BIT(30);
	if (t->l3proto == AF_INET) {
		e.ipv4.orig.src_ip = ntohl(t->src_v4.s_addr);
		e.ipv4.orig.dest_ip = ntohl(t->dst_v4.s_addr);
		e.ipv4.orig.src_port = ntohs(t->src_port);
		e.ipv4.orig.dest_port = ntohs(t->dst_port);
	} else {
		e.ib1 |= MTK_PPE_PKT_TYPE_IPV6_ROUTE_5T << 23;
		ipv6_addr_be32_to_cpu(e.ipv6.src_ip, t->src_v6.s6_addr32);
		ipv6_addr_be32_to_cpu(e.ipv6.dest_ip, t->dst_v6.s6_addr32);
		e.ipv6.src_port = ntohs(t->src_port);
		e.ipv6.dest_port = ntohs(t->dst_port);
	}
	id = c_lab.hash(&e) + ((iter + dir) & 3);
	memcpy(l->foe[dir] + 96 * id, &e, 96);
	l->rx(dir, skb, id, 0);
	return id;
}

/* C and Rust could agree on the wrong rewrite. Compare both to the
 * reverse direction of the original flow and to the chosen L2 path. */
static int verify(const struct mtk_foe_entry *e, int dir)
{
	const struct flow_offload_tuple *t = &flow.tuplehash[dir].tuple;
	const struct flow_offload_tuple *other = &flow.tuplehash[!dir].tuple;
	const struct mtk_foe_mac_info *mac;
	u32 ib2;

	if (t->l3proto == AF_INET) {
		const struct mtk_ipv4_tuple *n = &e->ipv4.new;

		CHECK(n->src_ip == ntohl(other->dst_v4.s_addr));
		CHECK(n->dest_ip == ntohl(other->src_v4.s_addr));
		CHECK(n->src_port == ntohs(other->dst_port));
		CHECK(n->dest_port == ntohs(other->src_port));
		mac = &e->ipv4.l2;
		ib2 = e->ipv4.ib2;
	} else {
		mac = &e->ipv6.l2;
		ib2 = e->ipv6.ib2;
	}
	CHECK(FIELD_GET(MTK_FOE_IB2_DEST_PORT_V2, ib2) == 2 - dir);
	CHECK(mac->src_mac_hi == get_unaligned_be32(t->out.h_source));
	CHECK(mac->src_mac_lo == get_unaligned_be16(t->out.h_source + 4));
	CHECK(mac->dest_mac_hi == get_unaligned_be32(t->out.h_dest));
	CHECK(mac->dest_mac_lo == get_unaligned_be16(t->out.h_dest + 4));
	if (other->encap_num && other->encap[0].proto == htons(ETH_P_PPP_SES)) {
		CHECK(mac->pppoe_id == 77 && mac->vlan1 == 99);
		CHECK((e->ib1 & MTK_FOE_IB1_BIND_PPPOE_V2) != 0);
	} else {
		CHECK(mac->vlan1 == (other->encap_num ? other->encap[0].id : 0));
		CHECK(mac->vlan2 == (other->encap_num == 2 ? other->encap[1].id : 0));
		CHECK(!(e->ib1 & MTK_FOE_IB1_BIND_PPPOE_V2));
	}
	return 0;
}

static int trial(struct lab *l, struct sk_buff *skb, bool expected, u8 image[2][96])
{
	struct flow_offload_work req = { .flowtable = ft, .flow = &flow };
	u32 *p[2];
	int i;

	CHECK(!test_bit(IPS_HW_OFFLOAD_BIT, &ct.status));
	flow_offload_work_add(&req);
	CHECK(test_bit(IPS_HW_OFFLOAD_BIT, &ct.status) == expected);
	if (!expected) {
		/* Even a rejected direction must not leave a cookie. */
		for (i = 0; i < 2; i++)
			CHECK(!nf_flow_offload_tuple(ft, &flow, NULL, i, 0,
				FLOW_CLS_DESTROY, NULL, &ft->flow_block.cb_list));
		return 0;
	}
	/* The producer has already dropped each temporary flow_rule and
	 * redirect's device reference. No adapter pointer may survive. */
	for (i = 0; i < 2; i++) {
		u16 id = learn(l, i, skb);

		p[i] = l->foe[i] + 96 * id;
		CHECK(FIELD_GET(MTK_FOE_IB1_STATE, *p[i]) == MTK_FOE_STATE_BIND);
		CHECK(!verify((void *)p[i], i));
		memcpy(image[i], p[i], 96);
		l->regs[i].values[0] = 9000 + i;
		l->regs[i].values[1] = (5 + i) << 16;
	}
	for (i = 0; i < 2; i++) {
		struct flow_stats stats = {};

		flow_offload_tuple_stats(&req, i, &stats);
		CHECK(stats.bytes == 9000 + i && stats.pkts == 5 + i);
		flow_offload_tuple_stats(&req, i, &stats);
		CHECK(!stats.bytes && !stats.pkts);
	}
	flow_offload_work_del(&req);
	CHECK(!test_bit(IPS_HW_OFFLOAD_BIT, &ct.status));
	CHECK(!((*p[0] | *p[1]) & MTK_FOE_IB1_STATE));
	return 0;
}

static int matrix(struct sk_buff *skb)
{
	u8 a[2][96] = {}, b[2][96] = {};
	int passed = 0, rejected = 0;

	for (iter = 0; iter < 66; iter++) {
		bool ipv6 = iter & 32;
		int nat = (iter >> 3) & 3, tags = (iter >> 1) & 3;
		int proto = iter & 1 ? IPPROTO_TCP : IPPROTO_UDP;
		bool expected = iter < 64 && !(ipv6 && nat);

		for (side = 0; side < 2; side++) {
			struct lab *l = side ? &rust_lab : &c_lab;

			ft = &tables[side];
			pair(l, ipv6, nat, tags, iter == 64 ? IPPROTO_GRE : proto);
			if (iter == 65)
				flow.tuplehash[1].tuple.out.hw_ifidx = 0;
			CHECK(!trial(l, skb, expected, side ? b : a));
		}
		if (expected) {
			CHECK(!memcmp(a, b, sizeof(a)));
			passed++;
		} else {
			rejected++;
		}
	}
	pr_info("PPE-LAB nf-bidirectional=%d nf-foe=%d nf-rejected=%d\n",
		passed, 2 * passed, rejected);
	return 0;
}

int ppe_test_netfilter(struct sk_buff *skb)
{
	struct net_device *registered[4];
	int nr = 0, bound = 0, rc, i;

	/* Separate flow blocks: the two drivers share neither their cookie
	 * namespaces nor offload callbacks. */
	for (side = 0; side < 2; side++) {
		struct lab *l = side ? &rust_lab : &c_lab;

		ft = &tables[side];
		init_rwsem(&ft->flow_block_lock);
		INIT_LIST_HEAD(&ft->flow_block.cb_list);
		write_pnet(&ft->net, &init_net);
		ft->flags = NF_FLOWTABLE_HW_OFFLOAD;
		l->wifi = l->dsa = -1;
		l->now = 31;
		ops[side].ndo_start_xmit = no_tx;
		ops[side].ndo_setup_tc = l->setup;
		for (i = 0; i < 2; i++) {
			struct net_device *d = l->dev[i];
			u8 addr[] = { 2, 1, 2, 3, 4, 5 + i };

			eth_hw_addr_set(d, addr);
			d->netdev_ops = &ops[side];
			d->hw_features |= NETIF_F_HW_TC;
			netif_carrier_off(d);
			rc = register_netdev(d);
			if (rc)
				goto cleanup;
			registered[nr++] = d;
			rc = setup(d, FLOW_BLOCK_BIND);
			if (rc)
				goto cleanup;
			bound++;
		}
	}
	rc = matrix(skb);
cleanup:
	if (test_bit(IPS_HW_OFFLOAD_BIT, &ct.status)) {
		struct flow_offload_work req = { .flowtable = ft, .flow = &flow };

		flow_offload_work_del(&req);
	}
	while (bound) {
		--bound;
		ft = &tables[bound / 2];
		if (setup(registered[bound], FLOW_BLOCK_UNBIND))
			rc = -EINVAL;
	}
	while (nr)
		unregister_netdev(registered[--nr]);
	for (i = 0; i < 2; i++)
		if (tables[i].flow_block.cb_list.next &&
		    !list_empty(&tables[i].flow_block.cb_list))
			rc = -EINVAL;
	return rc;
}
