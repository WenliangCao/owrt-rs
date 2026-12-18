// SPDX-License-Identifier: GPL-2.0-only
/* Linux-typed callbacks supplied by Rust. */
int mtk_get_link_ksettings(struct net_device *ndev,
				  struct ethtool_link_ksettings *cmd);
int mtk_set_link_ksettings(struct net_device *ndev,
				  const struct ethtool_link_ksettings *cmd);
void mtk_get_drvinfo(struct net_device *dev,
			    struct ethtool_drvinfo *info);
u32 mtk_get_msglevel(struct net_device *dev);
void mtk_set_msglevel(struct net_device *dev, u32 value);
int mtk_nway_reset(struct net_device *dev);
void mtk_get_strings(struct net_device *dev, u32 stringset, u8 *data);
int mtk_get_sset_count(struct net_device *dev, int sset);
void mtk_get_ethtool_stats(struct net_device *dev,
				  struct ethtool_stats *stats, u64 *data);
int mtk_get_rxnfc(struct net_device *dev, struct ethtool_rxnfc *cmd,
			 u32 *rule_locs);
int mtk_set_rxnfc(struct net_device *dev, struct ethtool_rxnfc *cmd);
void mtk_get_pauseparam(struct net_device *dev, struct ethtool_pauseparam *pause);
int mtk_set_pauseparam(struct net_device *dev, struct ethtool_pauseparam *pause);
int mtk_get_eee(struct net_device *dev, struct ethtool_keee *eee);
int mtk_set_eee(struct net_device *dev, struct ethtool_keee *eee);
