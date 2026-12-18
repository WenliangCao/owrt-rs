// SPDX-License-Identifier: GPL-2.0-only
/* QEMU only. Exercise both setup functions with real flowtable locks,
 * callback lists and device unregister. There is no PPE or wireless PHY. */
#include <linux/etherdevice.h>
#include <linux/module.h>
#include <net/pkt_cls.h>
#include <net/netns/generic.h>
#include "mtk_eth_soc.h"
#include "mtk_wed.h"
#include "bridge.h"
#include "tc.inc"

static const struct mtk_soc_data chip = { .offload_version = 2 };
static struct mtk_eth eth = { .soc = &chip };
static struct mtk_wed_hw hw = { .eth = &eth, .version = 2 };
static struct mtk_wed_device wed = { .hw = &hw };
static struct net_device *ports[3];
static struct net_device *first;
static bool rejected;
static unsigned int binds[2], unbinds[2];

int mtk_flow_offload_cmd(struct mtk_eth *e, struct flow_cls_offload *data, int index)
{
	WARN_ON_ONCE(1); /* no packets in this test */
	return -EOPNOTSUPP;
}

/* Force both namespace-specific flow_block locks to be held together.
 * One add and delete per namespace, with no dependency on userspace timing. */
static DECLARE_WAIT_QUEUE_HEAD(peers);
static atomic_t arrivals[2] = { ATOMIC_INIT(0), ATOMIC_INIT(0) };

static int parallel_setup(struct net_device *dev, struct flow_block_offload *f)
{
	atomic_t *count = &arrivals[f->command == FLOW_BLOCK_UNBIND];
	struct flow_block_cb *cb;
	int err;

	atomic_inc(count);
	wake_up_all(&peers);
	if (WARN_ON(!wait_event_timeout(peers, atomic_read(count) == 2, 5 * HZ)))
		return -ETIMEDOUT;
	err = wed_rs_setup_tc(&wed, dev, TC_SETUP_FT, f);
	if (WARN_ON(err || !list_is_singular(&f->cb_list)))
		return err ?: -EINVAL;
	cb = list_first_entry(&f->cb_list, struct flow_block_cb, list);
	WARN_ON(cb->cb_ident != dev);
	if (f->command == FLOW_BLOCK_BIND)
		WARN_ON(!list_empty(&cb->driver_list) || !cb->cb_priv || cb->refcnt != 1);
	else
		WARN_ON(cb->cb_priv || cb->refcnt);
	return 0;
}

static int setup(struct net_device *dev, enum tc_setup_type type, void *data)
{
	struct flow_block_offload *f = data;
	unsigned int i = dev == ports[1];
	int err;

	if (type != TC_SETUP_FT)
		return -EOPNOTSUPP;
	if (!net_eq(dev_net(dev), &init_net))
		return parallel_setup(dev, f);
	/* nft may reorder the device set. For the first transaction, use
	 * arrival order for dispatch and remember it through rollback. */
	if (!rejected && binds[0] && binds[1]) {
		WARN_ON(f->command != FLOW_BLOCK_BIND);
		rejected = true;
		return -ENOSPC;
	}
	if (!rejected && !first)
		first = dev;
	if (!rejected || (f->command == FLOW_BLOCK_UNBIND && first))
		i = dev != first;
	if (rejected && f->command == FLOW_BLOCK_BIND && first) {
		WARN_ON(unbinds[0] != 1 || unbinds[1] != 1);
		first = NULL;
	}
	err = i ? wed_rs_setup_tc(&wed, dev, type, f) : mtk_wed_setup_tc(&wed, dev, type, f);
	if (WARN_ON(err))
		return err;
	if (WARN_ON(!list_is_singular(&f->cb_list)))
		return -EINVAL;
	if (f->command == FLOW_BLOCK_BIND) {
		struct flow_block_cb *cb = list_first_entry(&f->cb_list, struct flow_block_cb, list);

		WARN_ON(cb->refcnt != 1 || !cb->cb_priv || cb->cb_ident != dev);
		if (i)
			WARN_ON(!list_empty(&cb->driver_list));
		binds[i]++;
	} else {
		unbinds[i]++;
	}
	return 0;
}

static netdev_tx_t drop(struct sk_buff *skb, struct net_device *dev)
{
	dev_kfree_skb_any(skb);
	return NETDEV_TX_OK;
}

static const struct net_device_ops ops = {
	.ndo_setup_tc = setup,
	.ndo_start_xmit = drop,
};

static unsigned int net_id;

static int ns_init(struct net *net)
{
	struct net_device **slot, *dev;
	int err;

	if (net_eq(net, &init_net))
		return 0;
	slot = net_generic(net, net_id);
	dev = alloc_etherdev(0);
	if (!dev)
		return -ENOMEM;
	dev_net_set(dev, net);
	strscpy(dev->name, "wedpeer");
	dev->netdev_ops = &ops;
	eth_hw_addr_random(dev);
	dev->features |= NETIF_F_HW_TC;
	err = register_netdev(dev);
	if (err)
		free_netdev(dev);
	else
		*slot = dev;
	return err;
}

static void ns_exit(struct net *net)
{
	struct net_device **slot = net_generic(net, net_id);

	if (*slot) {
		unregister_netdev(*slot);
		free_netdev(*slot);
	}
}

static struct pernet_operations test_ns = {
	.init = ns_init,
	.exit = ns_exit,
	.id = &net_id,
	.size = sizeof(struct net_device *),
};

static void remove_ports(unsigned int count)
{
	while (count) {
		struct net_device *dev = ports[--count];

		unregister_netdev(dev);
		free_netdev(dev);
	}
}

static int __init tc_init(void)
{
	int i, err;

	for (i = 0; i < ARRAY_SIZE(ports); i++) {
		struct net_device *dev = alloc_etherdev(0);

		if (!dev) {
			err = -ENOMEM;
			goto fail;
		}
		ports[i] = dev;
		snprintf(dev->name, IFNAMSIZ, "wedtest%d", i);
		dev->netdev_ops = &ops;
		eth_hw_addr_random(dev);
		dev->features |= NETIF_F_HW_TC;
		err = register_netdev(dev);
		if (err) {
			free_netdev(dev);
			goto fail;
		}
	}
	err = register_pernet_device(&test_ns);
	if (!err)
		return 0;
fail:
	remove_ports(i);
	return err;
}

static void __exit tc_exit(void)
{
	unregister_pernet_device(&test_ns);
	if (!WARN_ON(atomic_read(&arrivals[0]) != 2 || atomic_read(&arrivals[1]) != 2))
		pr_info("WED-NETNS-PASS\n");
	remove_ports(ARRAY_SIZE(ports));
	if (!WARN_ON(!rejected || binds[0] != 3 || binds[1] != 3 ||
		     unbinds[0] != 3 || unbinds[1] != 3))
		pr_info("WED-TC-PASS\n");
}
module_init(tc_init);
module_exit(tc_exit);
MODULE_LICENSE("GPL");
MODULE_DESCRIPTION("Isolated WED flowtable teardown test");
