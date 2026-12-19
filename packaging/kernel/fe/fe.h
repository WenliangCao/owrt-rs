/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef OWRT_FE_H
#define OWRT_FE_H

/* Linux owns these layouts and callback signatures. Only pointers, fixed-width
 * scalars and explicitly checked snapshots cross the private Rust boundary.
 */
#include <linux/of.h>
#include <linux/of_mdio.h>
#include <linux/of_net.h>
#include <linux/of_address.h>
#include <linux/mfd/syscon.h>
#include <linux/platform_device.h>
#include <linux/regmap.h>
#include <linux/clk.h>
#include <linux/pm_runtime.h>
#include <linux/if_vlan.h>
#include <linux/reset.h>
#include <linux/tcp.h>
#include <linux/ip.h>
#include <linux/ipv6.h>
#include <linux/interrupt.h>
#include <linux/pinctrl/devinfo.h>
#include <linux/phylink.h>
#include <linux/pcs/pcs-mtk-lynxi.h>
#include <linux/pcs/pcs-mtk-usxgmii.h>
#include <linux/phy/phy.h>
#include <linux/jhash.h>
#include <linux/bitfield.h>
#include <net/dsa.h>
#include <net/dst_metadata.h>
#include <net/gso.h>
#include <net/checksum.h>
#include <net/page_pool/helpers.h>

#include "../mtk_eth_soc.h"
#include "../mtk_wed.h"

#define RX_DESC_OFS(eth, i) ((i) << (eth)->soc->rx.desc_shift)
#define TX_DESC_OFS(eth, i) ((i) << (eth)->soc->tx.desc_shift)

static inline void fe_w32(struct mtk_eth *eth, u32 val, unsigned int reg)
{
	__raw_writel(val, eth->base + reg);
}

static inline u32 fe_r32(struct mtk_eth *eth, unsigned int reg)
{
	return __raw_readl(eth->base + reg);
}

/* Only release paths call this. WED observes the requested device even
 * during quarantine. All outstanding mappings still belong to the old one.
 */
static inline struct device *fe_dma_device(struct mtk_eth *eth)
{
	return eth->fe_retired_domain ?: eth->dma_dev;
}

/* DMA direction is shared, but Linux attaches programs to individual
 * netdevs. Derive the aggregate only on the control/allocation path; the
 * packet path uses the selected MAC's single RCU pointer directly.
 */
static inline bool fe_has_xdp(struct mtk_eth *eth)
{
	unsigned int i;

	for (i = 0; i < MTK_MAX_DEVS; i++)
		if (eth->mac[i] && rcu_access_pointer(eth->mac[i]->fe_prog))
			return true;
	return false;
}

void fe_quarantine_tables(struct device *dev);

extern int mtk_msg_level;
extern const struct net_device_ops mtk_netdev_ops;
extern const struct ethtool_ops mtk_ethtool_ops;
extern const struct of_device_id of_mtk_match[];

int mtk_mdio_init(struct mtk_eth *eth);
void mtk_mdio_cleanup(struct mtk_eth *eth);
void mtk_mdio_config(struct mtk_eth *eth);
int mtk_set_mac_address(struct net_device *dev, void *p);
bool mtk_uses_dsa(struct net_device *dev);
int mtk_device_event(struct notifier_block *n, unsigned long event, void *ptr);
void mtk_set_mcr_max_rx(struct mtk_mac *mac, u32 val);
int mtk_do_ioctl(struct net_device *dev, struct ifreq *ifr, int cmd);
void mtk_sgmii_destroy(struct mtk_eth *eth);
int mtk_sgmii_init(struct mtk_eth *eth);
int mtk_add_mac(struct mtk_eth *eth, struct device_node *np);
int mtk_mac_assign_address(struct mtk_eth *eth, int i, bool test_defer_only);

void mtk_stats_update_mac(struct mtk_mac *mac);
void mtk_stats_update(struct mtk_eth *eth);
void mtk_get_stats64(struct net_device *dev, struct rtnl_link_stats64 *stats);
netdev_features_t mtk_fix_features(struct net_device *dev, netdev_features_t features);
int mtk_set_features(struct net_device *dev, netdev_features_t features);

int mtk_poll_rx(struct napi_struct *napi, int budget, struct mtk_eth *eth);
int mtk_poll_tx(struct mtk_eth *eth, int budget);
netdev_tx_t mtk_start_xmit(struct sk_buff *skb, struct net_device *dev);
int mtk_xdp_xmit(struct net_device *dev, int num_frame, struct xdp_frame **frames, u32 flags);
int mtk_xdp_submit_frame(struct mtk_eth *eth, struct xdp_frame *frame,
			 struct net_device *dev, bool dma_map);
u16 mtk_select_queue(struct net_device *dev, struct sk_buff *skb, struct net_device *sb_dev);
void mtk_tx_unmap(struct mtk_eth *eth, struct mtk_tx_buf *buf, struct xdp_frame_bulk *bq, bool napi);
int mtk_start_dma(struct mtk_eth *eth);
bool mtk_stop_dma(struct mtk_eth *eth, u32 glo_cfg);
void mtk_dma_free(struct mtk_eth *eth);
bool mtk_page_pool_enabled(struct mtk_eth *eth);

const struct mtk_soc_data *fe_os_soc(struct mtk_eth *eth);
const char *fe_os_clock_name(u32 index);
struct net_device *fe_os_port(struct mtk_eth *eth, u32 index);
struct mtk_eth *fe_os_hw(struct net_device *dev);
struct mtk_mac *fe_os_mac(struct net_device *dev);
u32 fe_os_mtu(struct net_device *dev);
struct mtk_ppe *fe_os_ppe(struct mtk_eth *eth, u32 i);

int mtk_probe(struct platform_device *pdev);
void mtk_remove(struct platform_device *pdev);
void mtk_uninit(struct net_device *dev);
int mtk_open(struct net_device *dev);
int mtk_stop(struct net_device *dev);
int mtk_change_mtu(struct net_device *dev, int new_mtu);
int mtk_xdp(struct net_device *dev, struct netdev_bpf *xdp);
void mtk_tx_timeout(struct net_device *dev, unsigned int txqueue);
void mtk_hw_reset_monitor_work(struct work_struct *work);
void mtk_pending_work(struct work_struct *work);
void mtk_poll_controller(struct net_device *dev);
int mtk_napi_tx(struct napi_struct *napi, int budget);
int mtk_napi_rx(struct napi_struct *napi, int budget);
void mtk_dim_rx(struct work_struct *work);
void mtk_dim_tx(struct work_struct *work);
irqreturn_t mtk_handle_irq(int irq, void *eth);
irqreturn_t mtk_handle_irq_rx(int irq, void *eth);
irqreturn_t mtk_handle_irq_tx(int irq, void *eth);

#endif
