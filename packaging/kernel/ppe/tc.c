// SPDX-License-Identifier: GPL-2.0-only
/* Typed Linux dissector/action and net_device access. No hardware encoding. */
#include <linux/if_vlan.h>
#include <net/dsa.h>
#include <net/dst_metadata.h>
#include <net/flow_offload.h>
#include <net/ipv6.h>
#include <net/pkt_cls.h>
#include "bridge.h"
#include "../mtk_wed.h"

/* Do not release an old-style index into a generation-aware WED, or
 * vice versa. A partially restaged worktree must fail the build. */
#if defined(MTK_WED_ABI) != PPE_WED_GENERATION_ID
#error WED drivers and Linux WED headers must use the same ABI
#endif

DEFINE_MUTEX(ppe_tc_lock);
static LIST_HEAD(ppe_blocks);

void *ppe_os_device(void *object, u8 index, u32 populated)
{
	struct mtk_eth *eth = object;
	struct mtk_ppe *p;

	lockdep_assert_held(&ppe_tc_lock);
	if (index >= ARRAY_SIZE(eth->ppe))
		return NULL;
	p = eth->ppe[index];
	if (!p || os(p)->closed)
		return NULL;
	/* Only TC publishes/removes rules; empty cannot race admission
	 * while holding its mutex. RX only manages the child XArray. */
	return populated && xa_empty(&os(p)->rules) ? NULL : p;
}

static int ingress_index(struct mtk_eth *eth, int ifindex)
{
	struct net_device *dev;
	int i, id = -1;

	rcu_read_lock();
	dev = dev_get_by_index_rcu(&init_net, ifindex);
	for (i = 0; dev && i < ARRAY_SIZE(eth->netdev); i++) {
		if (eth->netdev[i] && eth->netdev[i]->netdev_ops == dev->netdev_ops) {
			struct mtk_mac *mac = netdev_priv(dev);

			id = READ_ONCE(mac->ppe_idx);
			break;
		}
	}
	rcu_read_unlock();
	return id;
}

int ppe_os_match(void *object, void *data, struct ppe_match *out)
{
	struct mtk_eth *eth = object;
	struct flow_cls_offload *f = data;
	struct flow_rule *r = flow_cls_offload_flow_rule(f);
	struct flow_match_control control;
	struct flow_match_basic basic;
	struct flow_match_meta meta;
	int ingress = -1;

	if (!r || !flow_rule_match_key(r, FLOW_DISSECTOR_KEY_META) ||
	    !flow_rule_match_key(r, FLOW_DISSECTOR_KEY_CONTROL) ||
	    !flow_rule_match_key(r, FLOW_DISSECTOR_KEY_BASIC))
		return -EOPNOTSUPP;
	flow_rule_match_meta(r, &meta);
	if (mtk_is_netsys_v2_or_greater(eth))
		ingress = ingress_index(eth, meta.key->ingress_ifindex);
	if (ingress >= eth->soc->ppe_num)
		return -EINVAL;
	out->ingress = ingress;
	flow_rule_match_control(r, &control);
	if (flow_rule_has_control_flags(control.mask->flags, f->common.extack))
		return -EOPNOTSUPP;
	flow_rule_match_basic(r, &basic);
	out->proto = basic.key->ip_proto;
	out->flags = PPE_META | PPE_CONTROL | PPE_BASIC;
	out->count = r->action.num_entries;
	switch (control.key->addr_type) {
	case 0: {
		struct flow_match_eth_addrs mac;

		if (!flow_rule_match_key(r, FLOW_DISSECTOR_KEY_ETH_ADDRS))
			return -EOPNOTSUPP;
		flow_rule_match_eth_addrs(r, &mac);
		memcpy(out->mac, mac.key->dst, ETH_ALEN);
		memcpy(out->mac + ETH_ALEN, mac.key->src, ETH_ALEN);
		if (flow_rule_match_key(r, FLOW_DISSECTOR_KEY_VLAN)) {
			struct flow_match_vlan vlan;

			flow_rule_match_vlan(r, &vlan);
			out->flags |= PPE_VLAN;
			out->tpid = be16_to_cpu(vlan.key->vlan_tpid);
			out->vid = vlan.key->vlan_id;
		}
		break;
	}
	case FLOW_DISSECTOR_KEY_IPV4_ADDRS: {
		struct flow_match_ipv4_addrs addrs;

		if (!flow_rule_match_key(r, FLOW_DISSECTOR_KEY_IPV4_ADDRS))
			return -EOPNOTSUPP;
		flow_rule_match_ipv4_addrs(r, &addrs);
		out->family = 4;
		out->src[0] = be32_to_cpu(addrs.key->src);
		out->dst[0] = be32_to_cpu(addrs.key->dst);
		break;
	}
	case FLOW_DISSECTOR_KEY_IPV6_ADDRS: {
		struct flow_match_ipv6_addrs addrs;

		if (!flow_rule_match_key(r, FLOW_DISSECTOR_KEY_IPV6_ADDRS))
			return -EOPNOTSUPP;
		flow_rule_match_ipv6_addrs(r, &addrs);
		out->family = 6;
		ipv6_addr_be32_to_cpu(out->src, addrs.key->src.s6_addr32);
		ipv6_addr_be32_to_cpu(out->dst, addrs.key->dst.s6_addr32);
		break;
	}
	default:
		return -EOPNOTSUPP;
	}
	out->flags |= PPE_ADDRESS;
	if (flow_rule_match_key(r, FLOW_DISSECTOR_KEY_PORTS)) {
		struct flow_match_ports ports;

		flow_rule_match_ports(r, &ports);
		out->flags |= PPE_PORTS;
		out->ports = (u32)be16_to_cpu(ports.key->src) << 16 |
			     be16_to_cpu(ports.key->dst);
	}
	return 0;
}

static const struct flow_action_entry *action_at(void *data, u32 index)
{
	struct flow_rule *rule = flow_cls_offload_flow_rule(data);

	if (!rule || index >= rule->action.num_entries)
		return NULL;
	return &rule->action.entries[index];
}

int ppe_os_action(void *data, u32 index, struct ppe_action *out)
{
	const struct flow_action_entry *a = action_at(data, index);

	if (!a)
		return -EINVAL;
	switch (a->id) {
	case FLOW_ACTION_MANGLE:
		switch (a->mangle.htype) {
		case FLOW_ACT_MANGLE_HDR_TYPE_ETH:
			out->op = PPE_ETH;
			break;
		case FLOW_ACT_MANGLE_HDR_TYPE_IP4:
			out->op = PPE_IP4;
			break;
		case FLOW_ACT_MANGLE_HDR_TYPE_TCP:
		case FLOW_ACT_MANGLE_HDR_TYPE_UDP:
			out->op = PPE_L4;
			break;
		default:
			return -EOPNOTSUPP;
		}
		out->offset = a->mangle.offset;
		out->mask = a->mangle.mask;
		out->value = a->mangle.val;
		break;
	case FLOW_ACTION_REDIRECT:
		out->op = PPE_TO;
		break;
	case FLOW_ACTION_CSUM:
		out->op = PPE_CSUM;
		break;
	case FLOW_ACTION_VLAN_PUSH:
		out->op = PPE_PUSH;
		out->offset = be16_to_cpu(a->vlan.proto);
		out->value = a->vlan.vid;
		break;
	case FLOW_ACTION_VLAN_POP:
		out->op = PPE_POP;
		break;
	case FLOW_ACTION_PPPOE_PUSH:
		out->op = PPE_PPPOE;
		out->value = a->pppoe.sid;
		break;
	default:
		return -EOPNOTSUPP;
	}
	return 0;
}

int ppe_os_path(void *object, void *data, u32 index, const u8 *dst,
		struct ppe_output *out)
{
	struct mtk_eth *eth = object;
	const struct flow_action_entry *a = action_at(data, index);
	struct net_device *dev;
	int i, err = -EOPNOTSUPP;

	if (!a || a->id != FLOW_ACTION_REDIRECT || !a->dev)
		return -EOPNOTSUPP;
	dev = a->dev;
	out->dsa = -1;
	rcu_read_lock();
	if (IS_ENABLED(CONFIG_NET_MEDIATEK_SOC_WED)) {
		struct net_device_path_stack st = {};

		if (!dev_fill_forward_path(dev, dst, &st) && st.num_paths > 0 &&
		    st.num_paths <= ARRAY_SIZE(st.path)) {
			struct net_device_path *p = &st.path[st.num_paths - 1];

			if (p->type == DEV_PATH_MTK_WDMA) {
				out->wireless = 1;
				out->index = p->mtk_wdma.wdma_idx;
				out->queue = p->mtk_wdma.queue;
				out->wcid = p->mtk_wdma.wcid;
				out->bss = p->mtk_wdma.bss;
				out->amsdu = p->mtk_wdma.amsdu;
				err = 0;
				goto done;
			}
		}
	}
#if IS_ENABLED(CONFIG_NET_DSA)
	{
		struct dsa_port *dp = dsa_port_from_netdev(dev);

		if (!IS_ERR(dp) && dp->cpu_dp && dp->cpu_dp->tag_ops &&
		    dp->cpu_dp->tag_ops->proto == DSA_TAG_PROTO_MTK) {
			if (dp->index > S8_MAX)
				goto done;
			out->dsa = dp->index;
			dev = dsa_port_to_conduit(dp);
		}
	}
#endif
	for (i = 0; dev && i < ARRAY_SIZE(eth->netdev); i++)
		if (eth->netdev[i] == dev) {
			out->index = i;
			err = 0;
			break;
		}
done:
	rcu_read_unlock();
	return err;
}

int ppe_os_mac(void *packet, struct ppe_frame *out)
{
	struct sk_buff *skb = packet;
	u8 storage[ETH_HLEN];
	const u8 *mac, *tag;
	int offset;

	if (!skb || !skb_mac_header_was_set(skb) ||
	    skb_mac_header(skb) < skb->head || skb_mac_header(skb) > skb_tail_pointer(skb))
		return -EINVAL;
	/* eth_type_trans pulled ETH_HLEN on GMAC; WED left data at the
	 * Ethernet header. Use the actual MAC offset in either case. */
	offset = skb_mac_header(skb) - skb->data;
	mac = skb_header_pointer(skb, offset, ETH_HLEN, storage);
	if (!mac)
		return -EINVAL;
	memcpy(out->mac, mac, 2 * ETH_ALEN);
	out->proto = ntohs(skb->protocol);
	offset += 2 * ETH_ALEN;
#if IS_ENABLED(CONFIG_NET_DSA)
	if (out->proto == ETH_P_XDSA) {
		if (!skb->dev || !netdev_uses_dsa(skb->dev) ||
		    skb->dev->dsa_ptr->tag_ops->proto != DSA_TAG_PROTO_MTK)
			return -EOPNOTSUPP;
		if (!skb_metadata_dst(skb))
			offset += 4;
		tag = skb_header_pointer(skb, offset, 2, storage);
		if (!tag)
			return -EINVAL;
		out->proto = get_unaligned_be16(tag);
	}
#endif
	if (out->proto == ETH_P_8021Q) {
		tag = skb_header_pointer(skb, offset + 2, 2, storage);
		if (!tag)
			return -EINVAL;
		out->vid = get_unaligned_be16(tag);
	}
	return 0;
}

void ppe_os_report(void *data, const struct ppe_stats *stats)
{
	struct flow_cls_offload *f = data;

	f->stats.pkts += stats->delta.packets;
	f->stats.bytes += stats->delta.bytes;
	f->stats.lastused = jiffies - (unsigned long)stats->idle * HZ;
}

int ppe_os_acquire(u8 index)
{
	int ret;

	if (index >= 3)
		return -EINVAL;
	ret = mtk_wed_flow_add(index);
#if PPE_WED_GENERATION_ID
	return ret;
#else
	return ret < 0 ? ret : index;
#endif
}

void ppe_os_release(int id)
{
#if !PPE_WED_GENERATION_ID
	if (WARN_ON_ONCE((unsigned int)id >= 3))
		return;
#endif
	mtk_wed_flow_remove(id);
}

/* Ethernet and WED use different callbacks but the same cookie namespace.
 * No table is initialized a second time when the second PPE probes. */
int mtk_eth_offload_init(struct mtk_eth *eth, u8 id)
{
	return id < ARRAY_SIZE(eth->ppe) && eth->ppe[id] &&
	       eth->ppe[id]->foe_table ? 0 : -ENODEV;
}

int mtk_flow_offload_cmd(struct mtk_eth *eth, struct flow_cls_offload *f, int index)
{
	int rc;
	u32 cmd;

	switch (f->command) {
	case FLOW_CLS_REPLACE:
		cmd = PPE_REPLACE;
		break;
	case FLOW_CLS_DESTROY:
		cmd = PPE_DESTROY;
		break;
	case FLOW_CLS_STATS:
		cmd = PPE_STATS;
		break;
	default:
		return -EOPNOTSUPP;
	}
	mutex_lock(&ppe_tc_lock);
	rc = owrt_ppe_command(eth, f, cmd, f->cookie, index);
	mutex_unlock(&ppe_tc_lock);
	return rc;
}

static int callback(enum tc_setup_type type, void *data, void *priv)
{
	struct net_device *dev = priv;
	struct mtk_mac *mac = netdev_priv(dev);

	if (!tc_can_offload(dev) || type != TC_SETUP_CLSFLOWER)
		return -EOPNOTSUPP;
	return mtk_flow_offload_cmd(mac->hw, data, 0);
}

int mtk_eth_setup_tc(struct net_device *dev, enum tc_setup_type type, void *data)
{
	struct mtk_mac *mac = netdev_priv(dev);
	struct flow_block_offload *f = data;
	struct flow_block_cb *cb;

	if ((type != TC_SETUP_BLOCK && type != TC_SETUP_FT) ||
	    !mac->hw->soc->offload_version ||
	    f->binder_type != FLOW_BLOCK_BINDER_TYPE_CLSACT_INGRESS)
		return -EOPNOTSUPP;

	f->driver_block_list = &ppe_blocks;
	cb = flow_block_cb_lookup(f->block, callback, dev);
	switch (f->command) {
	case FLOW_BLOCK_BIND:
		if (cb) {
			flow_block_cb_incref(cb);
			return 0;
		}
		cb = flow_block_cb_alloc(callback, dev, dev, NULL);
		if (IS_ERR(cb))
			return PTR_ERR(cb);
		flow_block_cb_incref(cb);
		flow_block_cb_add(cb, f);
		list_add_tail(&cb->driver_list, &ppe_blocks);
		return 0;
	case FLOW_BLOCK_UNBIND:
		if (!cb)
			return -ENOENT;
		if (!flow_block_cb_decref(cb)) {
			flow_block_cb_remove(cb, f);
			list_del(&cb->driver_list);
		}
		return 0;
	default:
		return -EOPNOTSUPP;
	}
}
