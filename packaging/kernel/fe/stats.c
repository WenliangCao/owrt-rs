// SPDX-License-Identifier: GPL-2.0-only
/* Linux network ABI accessors for the Rust FE statistics/control plane. */
#include "fe.h"
#include <net/page_pool/helpers.h>
#include "stats.h"

#define MTK_ETHTOOL_STAT(x) { #x, offsetof(struct mtk_hw_stats, x) }
#define MTK_ETHTOOL_XDP_STAT(x) { #x, offsetof(struct mtk_hw_stats, xdp_stats.x) }
/* strings used by ethtool */
static const struct mtk_ethtool_stats {
	char str[ETH_GSTRING_LEN];
	u32 offset;
} mtk_ethtool_stats[] = {
	MTK_ETHTOOL_STAT(tx_bytes),
	MTK_ETHTOOL_STAT(tx_packets),
	MTK_ETHTOOL_STAT(tx_skip),
	MTK_ETHTOOL_STAT(tx_collisions),
	MTK_ETHTOOL_STAT(rx_bytes),
	MTK_ETHTOOL_STAT(rx_packets),
	MTK_ETHTOOL_STAT(rx_overflow),
	MTK_ETHTOOL_STAT(rx_fcs_errors),
	MTK_ETHTOOL_STAT(rx_short_errors),
	MTK_ETHTOOL_STAT(rx_long_errors),
	MTK_ETHTOOL_STAT(rx_checksum_errors),
	MTK_ETHTOOL_STAT(rx_flow_control_packets),
	MTK_ETHTOOL_XDP_STAT(rx_xdp_redirect),
	MTK_ETHTOOL_XDP_STAT(rx_xdp_pass),
	MTK_ETHTOOL_XDP_STAT(rx_xdp_drop),
	MTK_ETHTOOL_XDP_STAT(rx_xdp_tx),
	MTK_ETHTOOL_XDP_STAT(rx_xdp_tx_errors),
	MTK_ETHTOOL_XDP_STAT(tx_xdp_xmit),
	MTK_ETHTOOL_XDP_STAT(tx_xdp_xmit_errors),
};
const struct ethtool_ops mtk_ethtool_ops = {
	.get_link_ksettings	= mtk_get_link_ksettings,
	.set_link_ksettings	= mtk_set_link_ksettings,
	.get_drvinfo		= mtk_get_drvinfo,
	.get_msglevel		= mtk_get_msglevel,
	.set_msglevel		= mtk_set_msglevel,
	.nway_reset		= mtk_nway_reset,
	.get_link		= ethtool_op_get_link,
	.get_strings		= mtk_get_strings,
	.get_sset_count		= mtk_get_sset_count,
	.get_ethtool_stats	= mtk_get_ethtool_stats,
	.get_pauseparam		= mtk_get_pauseparam,
	.set_pauseparam		= mtk_set_pauseparam,
	.get_rxnfc		= mtk_get_rxnfc,
	.set_rxnfc		= mtk_set_rxnfc,
	.get_eee		= mtk_get_eee,
	.set_eee		= mtk_set_eee,
};


#define OS(name, type, args, ...) \
	type fe_os_stats_##name args; \
	type fe_os_stats_##name args { __VA_ARGS__ }

OS(mac, struct mtk_mac *, (struct net_device *dev), return netdev_priv(dev);)
OS(at, struct mtk_mac *, (struct mtk_eth *eth, u32 index), return eth->mac[index];)
OS(hw, struct mtk_eth *, (struct mtk_mac *mac), return mac->hw;)
OS(refreshable, bool, (struct net_device *dev),
	return netif_running(dev) && netif_device_present(dev);)
OS(trylock, bool, (struct mtk_mac *mac, bool bh),
	return mac && mac->hw_stats && (bh ? spin_trylock_bh(&mac->hw_stats->stats_lock)
					 : spin_trylock(&mac->hw_stats->stats_lock));)
OS(unlock, void, (struct mtk_mac *mac, bool bh),
	if (bh)
		spin_unlock_bh(&mac->hw_stats->stats_lock);
	else
		spin_unlock(&mac->hw_stats->stats_lock);)
OS(begin, void, (struct mtk_mac *mac),
	lockdep_assert_held(&mac->hw_stats->stats_lock);
	u64_stats_update_begin(&mac->hw_stats->syncp);)
OS(end, void, (struct mtk_mac *mac),
	u64_stats_update_end(&mac->hw_stats->syncp);)
OS(fetch, u32, (struct mtk_mac *mac),
	return u64_stats_fetch_begin(&mac->hw_stats->syncp);)
OS(retry, bool, (struct mtk_mac *mac, u32 start),
	return u64_stats_fetch_retry(&mac->hw_stats->syncp, start);)

static_assert(MTK_MAX_DEVS == 3);
static_assert(MTK_MAX_LRO_IP_CNT == 2);
static_assert(MTK_MAX_RX_RING_NUM == 4);
static_assert(ETH_GSTRING_LEN == 32);
static_assert(ARRAY_SIZE(mtk_ethtool_stats) == 19);
static_assert(ETH_SS_STATS == 1);

OS(count_base, u32, (struct mtk_mac *mac),
	return mac->hw->soc->reg_map->gdm1_cnt + mac->hw_stats->reg_offset;)
OS(version, u8, (struct mtk_eth *eth),
	if (MTK_HAS_CAPS(eth->soc->caps, MTK_SOC_MT7628))
		return 0;
	return mtk_is_netsys_v3_or_greater(eth) ? 3 : 1;)
static_assert(MT7628_SDM_TPCNT == 0x0d00);
static_assert(MT7628_SDM_CS_ERR == 0x0d10);
OS(counter_add, void, (struct mtk_mac *mac, u32 i, u64 value),
	u64 *p = (void *)((char *)mac->hw_stats + mtk_ethtool_stats[i].offset);
	*p += value;)
OS(counter_read, u64, (struct mtk_mac *mac, u32 i),
	return READ_ONCE(*(u64 *)((char *)mac->hw_stats + mtk_ethtool_stats[i].offset));)

struct fe_rtnl_stats {
	u64 rx_packets, tx_packets, rx_bytes, tx_bytes, collisions;
	u64 rx_length_errors, rx_over_errors, rx_crc_errors, rx_errors, tx_aborted_errors;
};
OS(rtnl, void, (struct net_device *dev, struct rtnl_link_stats64 *out,
		const struct fe_rtnl_stats *in),
	out->rx_packets = in->rx_packets;
	out->tx_packets = in->tx_packets;
	out->rx_bytes = in->rx_bytes;
	out->tx_bytes = in->tx_bytes;
	out->collisions = in->collisions;
	out->rx_length_errors = in->rx_length_errors;
	out->rx_over_errors = in->rx_over_errors;
	out->rx_crc_errors = in->rx_crc_errors;
	out->rx_errors = in->rx_errors;
	out->tx_aborted_errors = in->tx_aborted_errors;
	out->tx_errors = READ_ONCE(dev->stats.tx_errors);
	out->rx_dropped = READ_ONCE(dev->stats.rx_dropped);
	out->tx_dropped = READ_ONCE(dev->stats.tx_dropped);)

OS(strings, void, (u8 *out, u32 i),
	memcpy(out, mtk_ethtool_stats[i].str, ETH_GSTRING_LEN);)
OS(pp_strings, void, (u8 *out), page_pool_ethtool_stats_get_strings(out);)
OS(pp_count, int, (void), return page_pool_ethtool_stats_get_count();)
OS(pp_pool, struct page_pool *, (struct mtk_eth *eth, u32 i),
	return eth->rx_ring[i].page_pool;)
#ifdef CONFIG_PAGE_POOL_STATS
static_assert(sizeof(struct page_pool_stats) <= 128);
static_assert(__alignof__(struct page_pool_stats) <= 8);
OS(pp_add, void, (struct page_pool *pp, struct page_pool_stats *out),
	page_pool_get_stats(pp, out);)
OS(pp_write, void, (u64 *out, struct page_pool_stats *in),
	page_pool_ethtool_stats_get(out, in);)
#else
OS(pp_add, void, (void *pp, void *out), (void)pp; (void)out;)
OS(pp_write, void, (u64 *out, void *in), (void)out; (void)in;)
#endif
OS(resetting, bool, (struct mtk_mac *mac),
	return test_bit(MTK_RESETTING, &mac->hw->state);)
OS(phy, struct phylink *, (struct mtk_mac *mac), return mac->phylink;)
OS(info, void, (struct mtk_eth *eth, struct ethtool_drvinfo *info, u32 count),
	strscpy(info->driver, eth->dev->driver->name, sizeof(info->driver));
	strscpy(info->bus_info, dev_name(eth->dev), sizeof(info->bus_info));
	info->n_stats = count;)
OS(msg_get, u32, (struct mtk_eth *eth), return READ_ONCE(eth->msg_enable);)
OS(msg_set, void, (struct mtk_eth *eth, u32 value), WRITE_ONCE(eth->msg_enable, value);)

static_assert(NETIF_F_LRO == (1ULL << 15));
static_assert(MTK_RING_MYIP_VLD == 0x200);
static_assert(TCP_V4_FLOW == 1);
static_assert(ETHTOOL_GRXRINGS == 0x2d);
static_assert(ETHTOOL_GRXCLSRLCNT == 0x2e);
static_assert(ETHTOOL_GRXCLSRULE == 0x2f);
static_assert(ETHTOOL_GRXCLSRLALL == 0x30);
static_assert(ETHTOOL_SRXCLSRLDEL == 0x31);
static_assert(ETHTOOL_SRXCLSRLINS == 0x32);
OS(current_features, u64, (struct net_device *dev), return dev->features;)
OS(hw_features, u64, (struct net_device *dev), return dev->hw_features;)
OS(keep_lro, void, (struct net_device *dev),
	netdev_info(dev, "RX flow is programmed, LRO should keep on\n");)
OS(slot_ip, u32, (struct mtk_mac *mac, u32 i), return (__force u32)mac->hwlro_ip[i];)
OS(slot_set, void, (struct mtk_mac *mac, u32 i, u32 ip), mac->hwlro_ip[i] = (__force __be32)ip;)
OS(mac_id, u32, (struct mtk_mac *mac), return mac->id;)
OS(lro_ctrl, u32, (u32 slot), return MTK_LRO_CTRL_DW2_CFG(slot);)
OS(lro_ip, u32, (u32 slot), return MTK_LRO_DIP_DW0_CFG(slot);)
OS(cmd, u32, (struct ethtool_rxnfc *cmd), return cmd->cmd;)
OS(cmd_data, void, (struct ethtool_rxnfc *cmd, u64 data), cmd->data = data;)
OS(cmd_count, u32, (struct ethtool_rxnfc *cmd), return cmd->rule_cnt;)
OS(cmd_set_count, void, (struct ethtool_rxnfc *cmd, u32 count), cmd->rule_cnt = count;)
OS(flow_type, u32, (struct ethtool_rxnfc *cmd), return cmd->fs.flow_type;)
OS(location, u32, (struct ethtool_rxnfc *cmd), return cmd->fs.location;)
OS(destination, u32, (struct ethtool_rxnfc *cmd),
	return (__force u32)cmd->fs.h_u.tcp_ip4_spec.ip4dst;)
OS(flow_output, void, (struct ethtool_rxnfc *cmd, u32 address),
	struct ethtool_rx_flow_spec *fs = &cmd->fs;
	fs->flow_type = TCP_V4_FLOW;
	fs->h_u.tcp_ip4_spec.ip4dst = (__force __be32)address;
	fs->m_u.tcp_ip4_spec.ip4dst = 0;
	fs->h_u.tcp_ip4_spec.ip4src = 0;
	fs->m_u.tcp_ip4_spec.ip4src = (__force __be32)U32_MAX;
	fs->h_u.tcp_ip4_spec.psrc = 0;
	fs->m_u.tcp_ip4_spec.psrc = (__force __be16)U16_MAX;
	fs->h_u.tcp_ip4_spec.pdst = 0;
	fs->m_u.tcp_ip4_spec.pdst = (__force __be16)U16_MAX;
	fs->h_u.tcp_ip4_spec.tos = 0;
	fs->m_u.tcp_ip4_spec.tos = U8_MAX;)

static_assert(MAC_EEE_WAKEUP_TIME_1000 == 0xff000000);
static_assert(MAC_EEE_WAKEUP_TIME_100 == 0xff0000);
static_assert(MAC_EEE_LPI_TXIDLE_THD == 0xff00);
static_assert(MAC_EEE_LPI_MODE == 1);
OS(eee_reg, u32, (struct mtk_mac *mac), return MTK_MAC_EEECR(mac->id);)
OS(eee_enabled, bool, (struct mtk_mac *mac),
	lockdep_assert_held(&mac->hw->page_lock);
	return READ_ONCE(mac->tx_lpi_enabled);)
OS(eee_get_timer, u32, (struct ethtool_keee *eee), return eee->tx_lpi_timer;)
OS(eee_report, void, (struct ethtool_keee *eee, bool enabled, u32 timer),
	eee->tx_lpi_enabled = enabled;
	eee->tx_lpi_timer = timer;)
OS(eee_cache, void, (struct mtk_mac *mac, struct ethtool_keee *eee, u32 threshold),
	lockdep_assert_held(&mac->hw->page_lock);
	WRITE_ONCE(mac->tx_lpi_enabled, eee->tx_lpi_enabled);
	WRITE_ONCE(mac->txidle_thd_ms, threshold);)
OS(eee_active, bool, (struct ethtool_keee *eee),
	return eee->eee_enabled && eee->eee_active && eee->tx_lpi_enabled;)
OS(eee_mcr, void, (struct mtk_mac *mac, bool active),
	const u32 bits = MAC_MCR_EEE100M | MAC_MCR_EEE1G;
	lockdep_assert_held(&mac->hw->page_lock);
	mtk_m32(mac->hw, active ? 0 : bits, active ? bits : 0, MTK_MAC_MCR(mac->id));)
