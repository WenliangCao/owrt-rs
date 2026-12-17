// SPDX-License-Identifier: GPL-2.0-only
/* Linux network-device, PHY, RCU and DMA-domain operations under RTNL. */
#include "fe.h"
#include "control.h"

u8 fe_os_active(struct mtk_eth *eth)
{
	return eth->fe_active;
}

void fe_os_set_active(struct mtk_eth *eth, u8 mask)
{
	/* Serialize the admission edge with external devmap producers. */
	spin_lock_bh(&eth->page_lock);
	WRITE_ONCE(eth->fe_active, mask);
	spin_unlock_bh(&eth->page_lock);
}

bool fe_os_retained(struct mtk_eth *eth)
{
	return eth->fe_retained;
}

void fe_os_retain(struct mtk_eth *eth, bool retain)
{
	eth->fe_retained = retain;
	if (retain)
		dev_err_ratelimited(eth->dev, "DMA still busy; retaining all ring mappings\n");
}

bool fe_os_ppe_pending(struct mtk_eth *eth)
{
	return eth->fe_ppe_pending;
}

void fe_os_ppe_pending_set(struct mtk_eth *eth, bool pending)
{
	eth->fe_ppe_pending = pending;
	if (pending)
		dev_err_ratelimited(eth->dev, "PPE did not stop; blocking table reuse\n");
}

bool fe_os_recovery_failed(struct mtk_eth *eth)
{
	ASSERT_RTNL();
	return eth->fe_recovery_failed;
}

void fe_os_control_reset(struct mtk_eth *eth)
{
	if (!test_bit(MTK_RESETTING, &eth->state))
		schedule_work(&eth->pending_work);
}

u32 fe_os_mac_id(struct mtk_mac *mac)
{
	return mac->id;
}

void fe_os_set_ppe(struct net_device *dev, u8 index)
{
	struct mtk_mac *mac = netdev_priv(dev);

	mac->ppe_idx = index;
}

bool fe_os_can_forward(struct mtk_eth *eth, u32 index)
{
#ifdef OWRT_RUST_PPE
	return mtk_ppe_running(eth->ppe[index]);
#else
	return eth->ppe[index] != NULL;
#endif
}

bool fe_os_dsa(struct net_device *dev)
{
	return netdev_uses_dsa(dev);
}

int fe_os_dsa_slot(struct mtk_eth *eth, u32 index)
{
	struct metadata_dst *md;

	if (eth->dsa_meta[index])
		return 0;
	md = metadata_dst_alloc(0, METADATA_HW_PORT_MUX, GFP_KERNEL);
	if (!md)
		return -ENOMEM;
	md->u.port_info.port_id = index;
	eth->dsa_meta[index] = md;
	return 0;
}

void fe_os_dsa_release(struct mtk_eth *eth, u32 index)
{
	struct metadata_dst *md = eth->dsa_meta[index];

	if (md)
		dst_release(&md->dst);
	eth->dsa_meta[index] = NULL;
}

int fe_os_phy_power(struct mtk_mac *mac, bool on)
{
	if (!mac->pextp)
		return 0;
	return on ? phy_power_on(mac->pextp) : phy_power_off(mac->pextp);
}

int fe_os_phy_connect(struct net_device *dev, struct mtk_mac *mac)
{
	int err = phylink_of_phy_connect(mac->phylink, mac->of_node, 0);

	if (err)
		netdev_err(dev, "mtk_open: could not attach PHY: %d\n", err);
	return err;
}

struct phylink *fe_os_link_handle(struct mtk_mac *mac)
{
	return mac->phylink;
}

void fe_os_queues(struct net_device *dev, bool start)
{
	if (start)
		netif_tx_start_all_queues(dev);
	else
		netif_tx_disable(dev);
}

bool fe_os_xdp_attached(struct mtk_eth *eth)
{
	return fe_has_xdp(eth);
}

bool fe_os_xdp_ready(struct mtk_eth *eth)
{
	struct page_pool *pool = eth->rx_ring[0].page_pool;

	return pool && page_pool_get_dma_dir(pool) == DMA_BIDIRECTIONAL;
}

struct bpf_prog *fe_os_xdp_exchange(struct mtk_mac *mac, struct bpf_prog *program)
{
	return rcu_replace_pointer(mac->fe_prog, program, lockdep_rtnl_is_held());
}

bool fe_os_xdp_request(struct netdev_bpf *bpf, struct bpf_prog **prog)
{
	if (bpf->command != XDP_SETUP_PROG)
		return false;
	*prog = bpf->prog;
	return true;
}

bool fe_os_hwlro(struct mtk_eth *eth)
{
	return eth->hwlro;
}

u32 fe_os_xdp_limit(void)
{
	return MTK_PP_MAX_BUF_SIZE;
}

void fe_os_xdp_reject(struct netdev_bpf *bpf, bool lro)
{
	if (lro)
		NL_SET_ERR_MSG_MOD(bpf->extack, "XDP not supported with HWLRO");
	else
		NL_SET_ERR_MSG_MOD(bpf->extack, "MTU too large for XDP");
}

void fe_os_invalid_mtu(struct net_device *dev)
{
	netdev_err(dev, "Invalid MTU for XDP mode\n");
}

void fe_os_set_mtu(struct net_device *dev, int mtu)
{
	WRITE_ONCE(dev->mtu, mtu);
}

void fe_os_failed_restart(struct mtk_eth *eth, struct net_device *dev)
{
	netif_alert(eth, ifup, dev, "Driver up/down cycle failed\n");
}

bool fe_os_up(struct net_device *dev)
{
	return (dev->flags & IFF_UP) != 0;
}

/* Linux requires a single list head throughout dev_close_many notifications. */
void fe_os_close_bundle(struct mtk_eth *eth, u8 mask)
{
	struct net_device *dev, *next;
	LIST_HEAD(closing);
	int i;

	for (i = 0; i < MTK_MAX_DEVS; i++)
		if (mask & BIT(i))
			list_add_tail(&eth->netdev[i]->close_list, &closing);
	dev_close_many(&closing, false);
	list_for_each_entry_safe(dev, next, &closing, close_list)
		list_del_init(&dev->close_list);
}

/* WED tests dma_dev before requesting the inverse transition. Publish
 * the destination even if a timeout forced us to retain the old mappings.
 * No producer or poller can run again before fe_os_domain_commit().
 */
void fe_os_domain_request(struct mtk_eth *eth, struct device *dev)
{
	struct device *previous = eth->dma_dev;

	eth->dma_dev = get_device(dev);
	if (eth->fe_retained && !eth->fe_retired_domain)
		eth->fe_retired_domain = previous;
	else
		put_device(previous);
}

void fe_os_domain_commit(struct mtk_eth *eth)
{
	put_device(eth->fe_retired_domain);
	eth->fe_retired_domain = NULL;
}

void fe_os_domain_put(struct mtk_eth *eth, bool idle)
{
	if (eth->fe_ppe_pending)
		fe_quarantine_tables(eth->dev);
	/* A pending PPE stop is independent of ring ownership. */
	if (idle || !eth->fe_retained || eth->fe_retired_domain)
		put_device(eth->dma_dev);
	if (!eth->fe_retained)
		fe_os_domain_commit(eth);
}
