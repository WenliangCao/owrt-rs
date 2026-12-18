// SPDX-License-Identifier: GPL-2.0-only
/* Linux object layouts, device-managed acquisition primitives and callbacks.
 * Order, lifetime and publication policy live in src/probe.rs.
 */
#include "fe.h"
#include "probe.h"
#include <linux/debugfs.h>

static_assert(MTK_FE_IRQ_SHARED == 0 && MTK_FE_IRQ_TX == 1 && MTK_FE_IRQ_RX == 2);
static_assert(MTK_FE_IRQ_NUM == 3 && MTK_ETH_SRAM_OFFSET == 0x40000);

int fe_os_allocate(struct platform_device *pdev, struct mtk_eth **out, u64 *phys)
{
	struct resource *res;
	struct mtk_eth *eth = devm_kzalloc(&pdev->dev, sizeof(*eth), GFP_KERNEL);

	if (!eth)
		return -ENOMEM;
	eth->soc = of_device_get_match_data(&pdev->dev);
	if (!eth->soc)
		return -ENODEV;
	eth->base = devm_platform_get_and_ioremap_resource(pdev, 0, &res);
	if (IS_ERR(eth->base))
		return PTR_ERR(eth->base);

	eth->dev = &pdev->dev;
	eth->dma_dev = get_device(eth->dev);
	eth->ip_align = MTK_HAS_CAPS(eth->soc->caps, MTK_SOC_MT7628) ? NET_IP_ALIGN : 0;
	eth->hwlro = MTK_HAS_CAPS(eth->soc->caps, MTK_HWLRO);
	eth->msg_enable = netif_msg_init(mtk_msg_level, MTK_DEFAULT_MSG_ENABLE);
	spin_lock_init(&eth->page_lock);
	spin_lock_init(&eth->tx_irq_lock);
	spin_lock_init(&eth->rx_irq_lock);
	spin_lock_init(&eth->dim_lock);
	eth->rx_dim.mode = DIM_CQ_PERIOD_MODE_START_FROM_EQE;
	eth->tx_dim.mode = DIM_CQ_PERIOD_MODE_START_FROM_EQE;
	INIT_WORK(&eth->rx_dim.work, mtk_dim_rx);
	INIT_WORK(&eth->tx_dim.work, mtk_dim_tx);
	INIT_WORK(&eth->pending_work, mtk_pending_work);
	INIT_DELAYED_WORK(&eth->reset.monitor_work, mtk_hw_reset_monitor_work);
	*phys = res->start;
	*out = eth;
	return 0;
}

int fe_os_sram(struct mtk_eth *eth, u64 phys, bool dedicated)
{
	struct platform_device *pdev = to_platform_device(eth->dev);
	const struct mtk_soc_data *soc = eth->soc;
	const bool qdma = MTK_HAS_CAPS(soc->caps, MTK_QDMA);
	struct resource *res = platform_get_resource(pdev, IORESOURCE_MEM, dedicated ? 1 : 0);
	u64 offset = dedicated ? 0 : MTK_ETH_SRAM_OFFSET;
	u64 tx_count = qdma ? MTK_QDMA_RING_SIZE : soc->tx.dma_size;
	u64 bytes, size;
	void __iomem *sram;

	/* Match the stock SRAM layout and dma.rs init_fq/init_tx/init_rx:
	 * QDMA free queue, TX ring, then normal PDMA RX ring. QDMA RX
	 * and HWLRO RX rings use separate coherent allocations.
	 */
	bytes = (((u64)soc->tx.fq_dma_size + tx_count) << soc->tx.desc_shift) +
		((u64)soc->rx.dma_size << soc->rx.desc_shift);
	if (!res || res->end < res->start)
		return dev_err_probe(eth->dev, -EINVAL, "missing descriptor SRAM resource\n");
	size = resource_size(res);
	if (offset > size || bytes > size - offset)
		return dev_err_probe(eth->dev, -EINVAL, "descriptor SRAM resource too small\n");

	/* Publish neither pointer nor DMA address until the layout fits. */
	if (dedicated) {
		sram = devm_ioremap_resource(eth->dev, res);
		if (IS_ERR(sram))
			return PTR_ERR(sram);
		eth->sram_base = (void __force *)sram;
		eth->phy_scratch_ring = res->start;
	} else {
		eth->sram_base = (void __force *)eth->base + offset;
		eth->phy_scratch_ring = phys + offset;
	}
	return 0;
}

int fe_os_set_dma_masks(struct mtk_eth *eth)
{
	if (dma_set_mask(eth->dev, DMA_BIT_MASK(36)) ||
	    dma_set_coherent_mask(eth->dev, DMA_BIT_MASK(32)))
		return dev_err_probe(eth->dev, -EINVAL, "Wrong DMA config\n");
	return 0;
}

int fe_os_syscon(struct mtk_eth *eth, u32 id)
{
	static const char * const names[] = { "mediatek,ethsys", "mediatek,infracfg",
					      "mediatek,pctl", "cci-control-port" };
	struct regmap *map = syscon_regmap_lookup_by_phandle(eth->dev->of_node, names[id]);

	if (id == 3) /* optional even for coherent devices */
		return IS_ERR(map) ? 0 : regmap_write(map, 0, 3);
	if (IS_ERR(map))
		return dev_err_probe(eth->dev, PTR_ERR(map), "no %s regmap\n", names[id]);
	if (id == 0)
		eth->ethsys = map;
	else if (id == 1)
		eth->infra = map;
	else
		eth->pctl = map;
	return 0;
}

int fe_os_irq_resource(struct mtk_eth *eth, u32 id, bool named)
{
	struct platform_device *pdev = to_platform_device(eth->dev);

	if (named)
		return platform_get_irq_byname_optional(pdev, id == MTK_FE_IRQ_TX ? "fe1" : "fe2");
	return platform_get_irq(pdev, id);
}

void fe_os_irq_number(struct mtk_eth *eth, u32 id, int irq)
{
	eth->irq[id] = irq;
}

int fe_os_clock_acquire(struct mtk_eth *eth, u32 id, bool required)
{
	const char *name = fe_os_clock_name(id);
	struct clk *clk = devm_clk_get(eth->dev, name);

	if (!IS_ERR(clk))
		eth->clks[id] = clk;
	else if (PTR_ERR(clk) == -EPROBE_DEFER)
		return -EPROBE_DEFER;
	else if (required)
		return dev_err_probe(eth->dev, -EINVAL, "clock %s not found\n", name);
	return 0;
}

struct device_node *fe_os_next_mac(struct mtk_eth *eth, struct device_node *prev)
{
	struct device_node *node = prev;

	while ((node = of_get_next_available_child(eth->dev->of_node, node)))
		if (of_device_is_compatible(node, "mediatek,eth-mac"))
			return node;
	return NULL;
}

int fe_os_napi_alloc(struct mtk_eth *eth)
{
	struct net_device *dev = alloc_netdev_dummy(0);

	if (!dev)
		return -ENOMEM;
	eth->dummy_dev = dev;
	dev->threaded = 1;
	strscpy(dev->name, "mtk_eth", sizeof(dev->name));
	netif_napi_add(dev, &eth->tx_napi, mtk_napi_tx);
	netif_napi_add(dev, &eth->rx_napi, mtk_napi_rx);
	return 0;
}

void fe_os_napi_free(struct mtk_eth *eth)
{
	netif_napi_del(&eth->rx_napi);
	netif_napi_del(&eth->tx_napi);
	free_netdev(eth->dummy_dev);
	eth->dummy_dev = NULL;
}

int fe_os_irq_claim(struct mtk_eth *eth, u32 id)
{
	static const irq_handler_t handlers[] = {
		mtk_handle_irq, mtk_handle_irq_tx, mtk_handle_irq_rx,
	};

	return devm_request_irq(eth->dev, eth->irq[id], handlers[id], 0,
				dev_name(eth->dev), eth);
}

void fe_os_irq_drop(struct mtk_eth *eth, u32 id)
{
	devm_free_irq(eth->dev, eth->irq[id], eth);
}

bool fe_os_bind_ppe(struct mtk_eth *eth, u32 id, u32 offset)
{
	eth->ppe[id] = mtk_ppe_init(eth, eth->base + offset, id);
	return eth->ppe[id] != NULL;
}

bool fe_os_ppe_owns_table(void)
{
	return IS_ENABLED(OWRT_RUST_PPE);
}

bool fe_os_has_table(struct mtk_eth *eth, u32 id)
{
	return eth->ppe[id] && eth->ppe[id]->foe_table;
}

void fe_os_table_drop(struct mtk_eth *eth)
{
#ifndef OWRT_RUST_PPE
	rhashtable_destroy(&eth->flow_table);
#endif
}

int fe_os_publish(struct mtk_eth *eth, struct net_device *dev)
{
	int err = register_netdev(dev);

	if (!err)
		netif_info(eth, probe, dev, "mediatek frame engine at 0x%08lx, irq %d\n",
			   dev->base_addr, eth->irq[MTK_FE_IRQ_SHARED]);
	return err;
}

void fe_os_driver_data(struct platform_device *pdev, struct mtk_eth *eth)
{
	platform_set_drvdata(pdev, eth);
}

struct mtk_eth *fe_os_bound(struct platform_device *pdev)
{
	return platform_get_drvdata(pdev);
}

/* Both WED providers expose one global registry and a void add API.
 * Reserve its sole FE writer before the first offer, not after add returns:
 * registration can publish ops even when a slot allocation later fails.
 */
static struct mtk_eth *fe_wed_supplier;

bool fe_os_offer_wed(struct mtk_eth *eth, u32 id, u32 offset, u64 phys)
{
	struct device_node *np;
	struct mtk_eth *owner;

	if (!IS_ENABLED(CONFIG_NET_MEDIATEK_SOC_WED))
		return false;
	np = of_parse_phandle(eth->dev->of_node, "mediatek,wed", id);
	if (!np)
		return false;
	owner = cmpxchg(&fe_wed_supplier, NULL, eth);
	if (owner && owner != eth) {
		of_node_put(np);
		return false;
	}
	mtk_wed_add_hw(np, eth, eth->base + offset, phys, id);
	return true;
}

bool fe_os_wed_owner(struct mtk_eth *eth)
{
	return READ_ONCE(fe_wed_supplier) == eth;
}

void fe_os_withdraw_wed(struct mtk_eth *eth)
{
	if (!fe_os_wed_owner(eth))
		return;
	mtk_wed_exit();
	xchg(&fe_wed_supplier, NULL);
}

void fe_os_stop_work(struct mtk_eth *eth)
{
	disable_delayed_work_sync(&eth->reset.monitor_work);
	disable_work_sync(&eth->pending_work);
#if !defined(OWRT_RUST_PPE) && defined(CONFIG_DEBUG_FS)
	/* Join readers of FOE/MIB before hardware stop or device teardown. */
	for (unsigned int i = 0; i < ARRAY_SIZE(eth->fe_ppe_debug); i++) {
		debugfs_remove_recursive(eth->fe_ppe_debug[i]);
		eth->fe_ppe_debug[i] = NULL;
	}
#endif
}

void fe_os_unpublish(struct net_device *dev, bool notifier)
{
	struct mtk_mac *mac = netdev_priv(dev);

	if (notifier)
		unregister_netdevice_notifier(&mac->device_notifier);
	if (dev->reg_state == NETREG_REGISTERED)
		unregister_netdev(dev);
}

void fe_os_forget_mac(struct mtk_eth *eth, u32 id)
{
	eth->mac[id] = NULL;
	eth->netdev[id] = NULL;
}
