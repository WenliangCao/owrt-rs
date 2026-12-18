// SPDX-License-Identifier: GPL-2.0-only
/* Linux module registration, frozen DT data and architecture MMIO accessors. */
#include "fe.h"
#include "board.inc"

int mtk_msg_level = -1;
module_param_named(msg_level, mtk_msg_level, int, 0);
MODULE_PARM_DESC(msg_level, "Message level (-1=defaults,0=none,...,16=all)");

/* src/board.rs only borrows immutable tables. No layout of struct mtk_eth,
 * net_device, sk_buff, or the Linux lock types is replicated there.
 */
static_assert(MTK_MAX_DEVS == 3 && MTK_MAX_DSA_PORTS == 7);
static_assert(MTK_CLK_MAX == 44 && ARRAY_SIZE(mtk_clks_source_name) == MTK_CLK_MAX);
static_assert(offsetof(struct mtk_soc_data, caps) == 16);
static_assert(offsetof(struct mtk_soc_data, required_clks) == 24);
static_assert(offsetof(struct mtk_soc_data, required_pctl) == 32);
static_assert(offsetof(struct mtk_soc_data, ppe_num) == 36);
static_assert(offsetof(struct mtk_soc_data, rx.irq_done_mask) == 76);
static_assert(sizeof(struct mtk_soc_data) == 96);
static_assert(offsetof(struct mtk_reg_map, pdma.irq_status) == 32);
static_assert(offsetof(struct mtk_reg_map, qdma) == 48);
static_assert(offsetof(struct mtk_reg_map, gdm1_cnt) == 132);
static_assert(offsetof(struct mtk_reg_map, wdma_base) == 152);
static_assert(sizeof(struct mtk_reg_map) == 172);
static_assert(MTK_SGMII == BIT(2) && MTK_ESW == BIT(5) && MTK_INFRA == BIT(8));
static_assert(MTK_SHARED_INT == BIT(11) && MTK_QDMA == BIT(13));
static_assert(MTK_SOC_MT7628 == BIT(14) && MTK_RSTCTRL_PPE1 == BIT(15));
static_assert(MTK_RSTCTRL_PPE2 == BIT(16) && MTK_SRAM == BIT(18) && MTK_36BIT_DMA == BIT(21));
static_assert(MTK_RX_ETH_HLEN == 18 && MTK_QDMA_NUM_QUEUES == 16);

const struct mtk_soc_data *fe_os_soc(struct mtk_eth *eth)
{
	return eth->soc;
}

const char *fe_os_clock_name(u32 index)
{
	return mtk_clks_source_name[index];
}

struct net_device *fe_os_port(struct mtk_eth *eth, u32 index)
{
	return eth->netdev[index];
}

struct mtk_eth *fe_os_hw(struct net_device *dev)
{
	struct mtk_mac *mac = netdev_priv(dev);

	return mac->hw;
}

struct mtk_mac *fe_os_mac(struct net_device *dev)
{
	return netdev_priv(dev);
}

u32 fe_os_mtu(struct net_device *dev)
{
	return READ_ONCE(dev->mtu);
}

struct mtk_ppe *fe_os_ppe(struct mtk_eth *eth, u32 i)
{
	return eth->ppe[i];
}

void mtk_w32(struct mtk_eth *eth, u32 val, unsigned int reg)
{
	__raw_writel(val, eth->base + reg);
}

u32 mtk_r32(struct mtk_eth *eth, unsigned int reg)
{
	return __raw_readl(eth->base + reg);
}

const struct net_device_ops mtk_netdev_ops = {
	.ndo_uninit = mtk_uninit,
	.ndo_open = mtk_open,
	.ndo_stop = mtk_stop,
	.ndo_start_xmit = mtk_start_xmit,
	.ndo_set_mac_address = mtk_set_mac_address,
	.ndo_validate_addr = eth_validate_addr,
	.ndo_eth_ioctl = mtk_do_ioctl,
	.ndo_change_mtu = mtk_change_mtu,
	.ndo_tx_timeout = mtk_tx_timeout,
	.ndo_get_stats64 = mtk_get_stats64,
	.ndo_fix_features = mtk_fix_features,
	.ndo_set_features = mtk_set_features,
#ifdef CONFIG_NET_POLL_CONTROLLER
	.ndo_poll_controller = mtk_poll_controller,
#endif
	.ndo_setup_tc = mtk_eth_setup_tc,
	.ndo_bpf = mtk_xdp,
	.ndo_xdp_xmit = mtk_xdp_xmit,
	.ndo_select_queue = mtk_select_queue,
};

static struct platform_driver mtk_driver = {
	.probe = mtk_probe,
	.remove_new = mtk_remove,
	.driver = {
		.name = "mtk_soc_eth",
		.of_match_table = of_mtk_match,
	},
};
module_platform_driver(mtk_driver);
MODULE_LICENSE("GPL");
MODULE_AUTHOR("John Crispin <blogic@openwrt.org>");
MODULE_DESCRIPTION("Ethernet driver for MediaTek SoC");
