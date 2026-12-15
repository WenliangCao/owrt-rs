// SPDX-License-Identifier: GPL-2.0-only
/* Linux platform and callback bindings. SoC data from MediaTek mtk_wed.c. */
#include <linux/mfd/syscon.h>
#include <linux/of_address.h>
#include <linux/of_platform.h>
#include <linux/platform_device.h>
#include <net/pkt_cls.h>
#include "../mtk_eth_soc.h"
#include "../mtk_wed.h"
#include "../mtk_wed_wo.h"
#include "bridge.h"

/* binding -> RTNL -> flow_offload_mutex -> hw_lock. The FE worker holds
 * binding across both callbacks, including the interval without RTNL.
 * A DMA device switch may close netdevs, so never hold hw_lock across it.
 */
static DEFINE_MUTEX(binding);
static DEFINE_MUTEX(hw_lock);
static struct mtk_wed_hw *slots[3];
static unsigned long isolated;
static unsigned long isolated_radios;
static int generation;
static struct mtk_wed_device *transition;

void mtk_wed_bind_lock(void) { mutex_lock(&binding); }
void mtk_wed_bind_unlock(void) { mutex_unlock(&binding); }
void wed_rs_hw_lock(void) { mutex_lock(&hw_lock); }
void wed_rs_hw_unlock(void) { mutex_unlock(&hw_lock); }

bool mtk_wed_ax3000t_profile(u32 ring, u32 npkt)
{
	return ring == MTK_WED_AX3000T_RX_RING_SIZE && npkt == MTK_WED_AX3000T_RX_NPKT;
}
EXPORT_SYMBOL_GPL(mtk_wed_ax3000t_profile);

/* WED v2 may attach the same radio to another free slot. Keep the AXI
 * radio (bit 0) and PCI domains 0 and 1 (bits 1 and 2) independent of
 * slot selection. A subsequent probe may have WED disabled entirely.
 */
bool mtk_wed_radio_isolated(int domain)
{
	return domain >= -1 && domain <= 1 &&
	       test_bit(domain + 1, &isolated_radios);
}
EXPORT_SYMBOL_GPL(mtk_wed_radio_isolated);

static int attach(struct mtk_wed_device *d) __releases(RCU)
{
	bool pinned = try_module_get(THIS_MODULE);
	int ret;

	rcu_read_unlock();
	if (!pinned)
		return -ENODEV;
	mutex_lock(&binding);
	ret = wed_rs_attach(d);
	mutex_unlock(&binding);
	if (ret)
		module_put(THIS_MODULE);
	return ret;
}

static void detach(struct mtk_wed_device *d)
{
	mutex_lock(&binding);
	wed_rs_detach(d);
	mutex_unlock(&binding);
	module_put(THIS_MODULE);
}

struct mtk_wed_device *wed_linux_attached(int index)
{
	struct mtk_wed_hw *hw;

	lockdep_assert_held(&hw_lock);
	if ((unsigned int)index >= ARRAY_SIZE(slots))
		return NULL;
	hw = slots[index];
	return hw && hw->wed_dev != transition ? hw->wed_dev : NULL;
}

static bool available(unsigned int i)
{
	return slots[i] && !slots[i]->wed_dev && !(isolated & BIT(i));
}

int wed_linux_claim(struct mtk_wed_device *d)
{
	struct mtk_wed_hw *hw;
	struct device *wlan;
	int i;

	lockdep_assert_held(&binding);
	lockdep_assert_held(&hw_lock);
	if (!d->wlan.init_buf || !d->wlan.platform_dev)
		return -EINVAL;
	if (d->wlan.bus_type == MTK_WED_BUS_PCIE) {
		wlan = &d->wlan.pci_dev->dev;
		i = pci_domain_nr(d->wlan.pci_dev->bus);
		if (mtk_wed_radio_isolated(i))
			goto poisoned;
		if ((unsigned int)i > 1 || !slots[i])
			return -ENODEV;
		if (available(i))
			goto found;
		if (mtk_wed_is_v1(slots[i]))
			return -ENODEV;
	} else if (d->wlan.bus_type == MTK_WED_BUS_AXI) {
		if (mtk_wed_radio_isolated(-1))
			goto poisoned;
		wlan = &d->wlan.platform_dev->dev;
	} else {
		return -EINVAL;
	}
	for (i = 0; i < ARRAY_SIZE(slots); i++)
		if (available(i))
			goto found;
	return -ENODEV;
found:
	hw = slots[i];
	if (d->wlan.ax_rx_ring_size &&
	    (hw->version != 2 || d->wlan.bus_type != MTK_WED_BUS_AXI ||
	     !mtk_wed_ax3000t_profile(d->wlan.ax_rx_ring_size, d->wlan.rx_npkt)))
		return -EINVAL;
	if ((hw->version == 2 || d->wlan.hw_rro) &&
	    (!d->wlan.init_rx_buf || !d->wlan.release_rx_buf))
		return -EINVAL;
	/* Supplier removal must unbind WLAN before Ethernet loses MMIO. */
	if (!device_link_add(wlan, hw->eth->dev, DL_FLAG_AUTOREMOVE_CONSUMER))
		return -ENODEV;
	/* If device_links_busy() ran first, the new link cannot make
	 * supplier removal wait for this consumer. Otherwise the link is
	 * already visible and the core waits for consumer probe/unbind. */
	if (READ_ONCE(hw->eth->dev->links.status) == DL_DEV_UNBINDING)
		return -ENODEV;
	/* A delayed PPE destroy from an old binding must not release a new
	 * binding's final flow. Never recycle an ID within this boot. */
	if (generation == INT_MAX >> 2)
		return -EOVERFLOW;
	hw->flow_id = (++generation << 2) | i;
	hw->wed_dev = d;
	d->hw = hw;
	d->dev = hw->dev;
	d->irq = hw->irq;
	d->wdma_idx = i;
	d->version = hw->version;
	d->last_error = 0;
	hw->pcie_base = mtk_wed_get_pcie_base(d);
	dev_info(wlan, "attaching wed device %d version %d\n", i, d->version);
	return 0;
poisoned:
	WRITE_ONCE(d->last_error, -EHWPOISON);
	return -EHWPOISON;
}

void wed_linux_unclaim(struct mtk_wed_device *d, int error)
{
	struct mtk_wed_hw *hw = d->hw;

	if (error) {
		int domain = d->wlan.bus_type == MTK_WED_BUS_AXI ? -1 :
			pci_domain_nr(d->wlan.pci_dev->bus);

		/* attach already holds the provider. Preserve isolation across
		 * WLAN unload and reload, even if Ethernet is also modular. */
		if (!test_and_set_bit(domain + 1, &isolated_radios))
			__module_get(THIS_MODULE);
		isolated |= BIT(hw->index);
		dev_err(d->dev, "WED %d isolated until reboot (%d)\n", hw->index, error);
	}
	hw->wed_dev = NULL;
	memset(d, 0, sizeof(*d));
	/* mt76 must not release its own DMA pages on an unconfirmed stop. */
	WRITE_ONCE(d->last_error, error);
}

void wed_linux_eth_dma(struct mtk_wed_device *d, bool active)
{
	struct mtk_eth *eth = d->hw->eth;
	int i;

	if (active) {
		if (eth->dma_dev != eth->dev || !of_dma_is_coherent(eth->dev->of_node))
			return;
	} else {
		if (eth->dma_dev == eth->dev)
			return;
		for (i = 0; i < ARRAY_SIZE(slots); i++)
			if (i != d->hw->index && wed_linux_attached(i))
				return;
	}
	transition = d;
	mutex_unlock(&hw_lock);
	mtk_eth_set_dma_device(eth, active ? d->dev : eth->dev);
	mutex_lock(&hw_lock);
	transition = NULL;
}

int wed_linux_fe_reset(struct mtk_wed_device *d, bool complete)
{
	int err = 0;

	lockdep_assert_held(&binding);
	mutex_unlock(&hw_lock);
	if (complete) {
		if (d->wlan.reset_complete)
			d->wlan.reset_complete(d);
	} else if (d->wlan.reset) {
		err = d->wlan.reset(d);
		if (err)
			dev_err(d->dev, "wlan reset failed: %d\n", err);
	}
	mutex_lock(&hw_lock);
	return err;
}

static void ppe_check(struct mtk_wed_device *d, struct sk_buff *skb, u32 reason, u32 hash)
{
	struct mtk_ppe *ppe;

	if (reason != MTK_PPE_CPU_REASON_HIT_UNBIND_RATE_REACHED || !skb ||
	    hash >= MTK_PPE_ENTRIES || !pskb_may_pull(skb, ETH_HLEN))
		return;
	ppe = d->hw->eth->ppe[d->hw->index];
	if (!ppe)
		return;
	skb_reset_mac_header(skb);
	skb->protocol = eth_hdr(skb)->h_proto;
	mtk_ppe_check_skb(ppe, skb, hash);
}

struct tc_binding {
	struct mtk_wed_hw *hw;
	struct net_device *dev;
};

static int tc_command(enum tc_setup_type type, void *data, void *priv)
{
	struct tc_binding *b = priv;

	if (type != TC_SETUP_CLSFLOWER || !tc_can_offload(b->dev))
		return -EOPNOTSUPP;
	return mtk_flow_offload_cmd(b->hw->eth, data, b->hw->index);
}

static void tc_release(void *priv)
{
	kfree(priv);
}

static int setup_tc(struct mtk_wed_device *d, struct net_device *dev,
		    enum tc_setup_type type, void *data)
{
	static LIST_HEAD(blocks);
	struct flow_block_offload *f = data;
	struct flow_block_cb *cb;
	struct tc_binding *b;

	if ((type != TC_SETUP_BLOCK && type != TC_SETUP_FT) || d->version == 1 ||
	    !d->hw->eth->soc->offload_version ||
	    f->binder_type != FLOW_BLOCK_BINDER_TYPE_CLSACT_INGRESS)
		return -EOPNOTSUPP;
	f->driver_block_list = &blocks;
	cb = flow_block_cb_lookup(f->block, tc_command, dev);
	if (f->command == FLOW_BLOCK_UNBIND) {
		if (!cb)
			return -ENOENT;
		if (!flow_block_cb_decref(cb)) {
			flow_block_cb_remove(cb, f);
			list_del(&cb->driver_list);
		}
		return 0;
	}
	if (f->command != FLOW_BLOCK_BIND)
		return -EOPNOTSUPP;
	if (!cb) {
		b = kmalloc(sizeof(*b), GFP_KERNEL);
		if (!b)
			return -ENOMEM;
		b->hw = d->hw;
		b->dev = dev;
		cb = flow_block_cb_alloc(tc_command, dev, b, tc_release);
		if (IS_ERR(cb)) {
			kfree(b);
			return PTR_ERR(cb);
		}
		flow_block_cb_add(cb, f);
		list_add_tail(&cb->driver_list, &blocks);
	}
	flow_block_cb_incref(cb);
	return 0;
}

static const struct mtk_wed_ops ops = {
	.attach = attach,
	.detach = detach,
	.tx_ring_setup = wed_rs_tx_ring_setup,
	.rx_ring_setup = wed_rs_rx_ring_setup,
	.txfree_ring_setup = wed_rs_txfree_ring_setup,
	.msg_update = mtk_wed_mcu_msg_update,
	.start = wed_rs_start,
	.stop = wed_rs_stop,
	.reset_dma = wed_rs_reset_dma,
	.reg_read = wed_linux_read,
	.reg_write = wed_linux_write,
	.irq_get = wed_rs_irq_get,
	.irq_set_mask = wed_rs_irq_set_mask,
	.ppe_check = ppe_check,
	.setup_tc = setup_tc,
	.start_hw_rro = wed_rs_start_hw_rro,
	.rro_rx_ring_setup = wed_rs_rro_rx_ring_setup,
	.msdu_pg_rx_ring_setup = wed_rs_msdu_pg_rx_ring_setup,
	.ind_rx_ring_setup = wed_rs_ind_rx_ring_setup,
};

static const struct mtk_wed_soc_data soc[] = {
	[1] = { .regmap = { .tx_bm_tkid = 0x88, .wpdma_rx_ring = { 0x770 } },
		.tx_ring_desc_size = 16, .wdma_desc_size = 16 },
	[2] = { .regmap = { .tx_bm_tkid = 0xc8, .wpdma_rx_ring = { 0x770 } },
		.tx_ring_desc_size = 16, .wdma_desc_size = 32 },
	[3] = { .regmap = { .tx_bm_tkid = 0xc8, .wpdma_rx_ring = { 0x7d0, 0x7d8 } },
		.tx_ring_desc_size = 8, .wdma_desc_size = 32 },
};

void mtk_wed_add_hw(struct device_node *np, struct mtk_eth *eth,
		    void __iomem *wdma, phys_addr_t phys, int i)
{
	struct device_node *node = eth->dev->of_node;
	struct platform_device *pdev;
	struct mtk_wed_hw *hw;
	u8 version = eth->soc->version;

	if (!np)
		return;
	if ((unsigned int)i >= ARRAY_SIZE(slots) || !version || version >= ARRAY_SIZE(soc))
		goto put_node;
	pdev = of_find_device_by_node(np);
	if (!pdev)
		goto put_node;
	hw = kzalloc(sizeof(*hw), GFP_KERNEL);
	if (!hw)
		goto put_dev;
	hw->irq = platform_get_irq(pdev, 0);
	hw->regs = syscon_regmap_lookup_by_phandle(np, NULL);
	if (hw->irq < 0 || IS_ERR(hw->regs))
		goto free;
	hw->node = np;
	hw->eth = eth;
	hw->dev = &pdev->dev;
	hw->wdma_phy = phys;
	hw->wdma = wdma;
	hw->index = i;
	hw->version = version;
	hw->soc = &soc[version];
	if (version == 1) {
		hw->mirror = syscon_regmap_lookup_by_phandle(node, "mediatek,pcie-mirror");
		hw->hifsys = syscon_regmap_lookup_by_phandle(node, "mediatek,hifsys");
		if (IS_ERR(hw->mirror) || IS_ERR(hw->hifsys))
			goto free;
		if (!i) {
			regmap_write(hw->mirror, 0, 0);
			regmap_write(hw->mirror, 4, 0);
		}
	}
	mutex_lock(&binding);
	mutex_lock(&hw_lock);
	if (slots[i] || (isolated & BIT(i))) {
		mutex_unlock(&hw_lock);
		mutex_unlock(&binding);
		goto free;
	}
	mtk_wed_hw_add_debugfs(hw);
	slots[i] = hw;
	rcu_assign_pointer(mtk_soc_wed_ops, &ops);
	mutex_unlock(&hw_lock);
	mutex_unlock(&binding);
	return;
free:
	kfree(hw);
put_dev:
	put_device(&pdev->dev);
put_node:
	of_node_put(np);
}

void mtk_wed_exit(void)
{
	int i;

	mutex_lock(&binding);
	rcu_assign_pointer(mtk_soc_wed_ops, NULL);
	synchronize_rcu();
	for (i = 0; i < ARRAY_SIZE(slots); i++) {
		struct mtk_wed_hw *hw;

		mutex_lock(&hw_lock);
		hw = slots[i];
		slots[i] = NULL;
		mutex_unlock(&hw_lock);
		if (!hw)
			continue;
		debugfs_remove(hw->debugfs_dir);
		if (WARN_ON(hw->wed_dev) || (isolated & BIT(i)))
			continue;
		put_device(hw->dev);
		of_node_put(hw->node);
		kfree(hw);
	}
	mutex_unlock(&binding);
}
