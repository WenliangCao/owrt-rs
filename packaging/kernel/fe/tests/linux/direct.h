/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef FE_DIRECT_H
#define FE_DIRECT_H
const struct net_device_ops *fe_direct_netdev_ops(void);
const struct ethtool_ops *fe_direct_ethtool_ops(void);
int fe_direct_rx(struct mtk_eth *eth, int budget);
int fe_direct_tx(struct mtk_eth *eth, int budget);
void fe_direct_free(struct mtk_eth *eth);
/* Used by the optional valid-payload arm, not by the slot fixture. */
int fe_direct_start_dma(struct mtk_eth *eth);
#endif
