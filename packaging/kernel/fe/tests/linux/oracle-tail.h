/* SPDX-License-Identifier: GPL-2.0-only */
/* Included by the test-only copy of mtk_eth_soc.c, after the static callbacks. */
#if !defined(FE_DIRECT_TEST) || defined(OWRT_RUST_FE)
#error the C oracle tail belongs to the disposable C test arm only
#endif
#include "fe_direct.h"

const struct net_device_ops *fe_direct_netdev_ops(void) { return &mtk_netdev_ops; }
const struct ethtool_ops *fe_direct_ethtool_ops(void) { return &mtk_ethtool_ops; }
int fe_direct_rx(struct mtk_eth *eth, int budget)
{
	return mtk_poll_rx(&eth->rx_napi, budget, eth);
}
int fe_direct_tx(struct mtk_eth *eth, int budget) { return mtk_poll_tx(eth, budget); }
void fe_direct_free(struct mtk_eth *eth) { mtk_dma_free(eth); }
int fe_direct_start_dma(struct mtk_eth *eth) { return mtk_start_dma(eth); }
