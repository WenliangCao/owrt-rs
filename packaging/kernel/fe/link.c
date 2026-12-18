// SPDX-License-Identifier: GPL-2.0-only
#include "fe.h"
#include <linux/of_mdio.h>
#include "link.h"

int fe_link_mdio_c22_read(struct mii_bus *, int, int);
int fe_link_mdio_c22_write(struct mii_bus *, int, int, u16);
int fe_link_mdio_c45_read(struct mii_bus *, int, int, int);
int fe_link_mdio_c45_write(struct mii_bus *, int, int, int, u16);

static_assert(MTK_PHY_IAC == 0x10004 && PHY_IAC_ACCESS == BIT(31));
static_assert(PHY_IAC_REG_MASK == GENMASK(29, 25) && PHY_IAC_ADDR_MASK == GENMASK(24, 20));
static_assert(PHY_IAC_CMD_MASK == GENMASK(19, 18) && PHY_IAC_START_MASK == GENMASK(17, 16));
static_assert(PHY_IAC_DATA_MASK == 0xffff && MDC_MAX_FREQ == 25000000 && MDC_MAX_DIVIDER == 63);
static_assert(MTK_PPSC == 0x10000 && PPSC_MDC_CFG == GENMASK(29, 24) && PPSC_MDC_TURBO == BIT(20));
static_assert(MTK_MAC_MISC_V3 == 0x10010 && MISC_MDC_TURBO == BIT(4));

u64 fe_os_link_mdio_deadline(void)
{
	return jiffies + PHY_IAC_TIMEOUT;
}

bool fe_os_link_mdio_expired(u64 deadline)
{
	return time_after(jiffies, (unsigned long)deadline);
}

void fe_os_link_resched(void)
{
	cond_resched();
}

int fe_os_link_mdio_timeout(struct mtk_eth *eth)
{
	dev_err(eth->dev, "mdio: MDIO timeout\n");
	return -ETIMEDOUT;
}

struct mtk_eth *fe_os_link_mdio_eth(struct mii_bus *bus)
{
	return bus->priv;
}

struct device_node *fe_os_link_mdio_node(struct mtk_eth *eth)
{
	struct device_node *node = of_get_child_by_name(eth->dev->of_node, "mdio-bus");

	if (!node)
		dev_err(eth->dev, "no %s child node found", "mdio-bus");
	return node;
}

struct mii_bus *fe_os_link_mdio_alloc(struct mtk_eth *eth, struct device_node *node)
{
	struct mii_bus *bus = devm_mdiobus_alloc(eth->dev);

	if (!bus)
		return NULL;
	bus->name = "mdio";
	bus->read = fe_link_mdio_c22_read;
	bus->write = fe_link_mdio_c22_write;
	bus->read_c45 = fe_link_mdio_c45_read;
	bus->write_c45 = fe_link_mdio_c45_write;
	bus->priv = eth;
	bus->parent = eth->dev;
	snprintf(bus->id, MII_BUS_ID_SIZE, "%pOFn", node);
	return bus;
}

/* Probe/remove serialize this pointer; the MDIO bus lock separately
 * excludes controller reset from in-flight PHY/switch transactions. */
void fe_os_link_mdio_lock(struct mtk_eth *eth)
{
	if (eth->mii_bus)
		mutex_lock(&eth->mii_bus->mdio_lock);
}
void fe_os_link_mdio_unlock(struct mtk_eth *eth)
{
	if (eth->mii_bus)
		mutex_unlock(&eth->mii_bus->mdio_lock);
}
struct mii_bus *fe_os_link_mdio_take_bus(struct mtk_eth *eth)
{
	struct mii_bus *bus = eth->mii_bus;

	eth->mii_bus = NULL;
	return bus;
}

u32 fe_os_link_mdio_frequency(struct device_node *node)
{
	u32 val;

	return of_property_read_u32(node, "clock-frequency", &val) ? 2500000 : val;
}

int fe_os_link_mdio_bad_frequency(struct mtk_eth *eth)
{
	dev_err(eth->dev, "MDIO clock frequency out of range");
	return -EINVAL;
}

u32 fe_os_link_mdio_divider(struct mtk_eth *eth)
{
	return eth->mdc_divider;
}

void fe_os_link_mdio_set_divider(struct mtk_eth *eth, u32 divider)
{
	eth->mdc_divider = divider;
}

bool fe_os_link_is_v3(struct mtk_eth *eth)
{
	return mtk_is_netsys_v3_or_greater(eth);
}

void fe_os_link_node_put(struct device_node *node);
int fe_os_link_mdio_register(struct mii_bus *bus, struct device_node *node);
void fe_os_link_mdio_debug(struct mtk_eth *eth, u32 freq);
bool fe_os_link_node_available(struct device_node *node);

bool fe_os_link_node_available(struct device_node *node)
{
	return of_device_is_available(node);
}

void fe_os_link_node_put(struct device_node *node)
{
	of_node_put(node);
}
int fe_os_link_mdio_register(struct mii_bus *bus, struct device_node *node)
{
	int ret = of_mdiobus_register(bus, node);

	if (!ret)
		((struct mtk_eth *)bus->priv)->mii_bus = bus;
	return ret;
}
void fe_os_link_mdio_debug(struct mtk_eth *eth, u32 freq)
{
	dev_dbg(eth->dev, "MDC is running on %d Hz\n", freq);
}

struct mtk_mac *fe_os_link_mac(struct net_device *dev) { return netdev_priv(dev); }
struct mtk_eth *fe_os_link_hw(struct mtk_mac *mac) { return mac->hw; }
bool fe_os_link_resetting(struct mtk_eth *eth) { return test_bit(MTK_RESETTING, &eth->state); }
void fe_os_link_page_lock(struct mtk_eth *eth) { spin_lock_bh(&eth->page_lock); }
void fe_os_link_page_unlock(struct mtk_eth *eth) { spin_unlock_bh(&eth->page_lock); }
const u8 *fe_os_link_dev_addr(struct net_device *dev) { return dev->dev_addr; }

u32 fe_os_link_mac_addr_reg(struct mtk_mac *mac, bool high)
{
	if (MTK_HAS_CAPS(mac->hw->soc->caps, MTK_SOC_MT7628))
		return high ? MT7628_SDM_MAC_ADRH : MT7628_SDM_MAC_ADRL;
	return high ? MTK_GDMA_MAC_ADRH(mac->id) : MTK_GDMA_MAC_ADRL(mac->id);
}

static_assert(MAC_MCR_MAX_RX_MASK == GENMASK(25, 24));
static_assert(MAC_MCR_MAX_RX_1518 == 0 && MAC_MCR_MAX_RX_1536 == 1 &&
	      MAC_MCR_MAX_RX_1552 == 2 && MAC_MCR_MAX_RX_2048 == 3);
static_assert(SIOCGMIIPHY == 0x8947 && SIOCGMIIREG == 0x8948 && SIOCSMIIREG == 0x8949);

int fe_os_link_mcr_reg(struct mtk_mac *mac)
{
	if (MTK_HAS_CAPS(mac->hw->soc->caps, MTK_SOC_MT7628))
		return -1;
	return MTK_MAC_MCR(mac->id);
}

struct phylink *fe_os_link_phylink(struct mtk_mac *mac) { return mac->phylink; }

int fe_os_link_dt_address(struct mtk_eth *eth, int index)
{
	return of_get_ethdev_address(eth->mac[index]->of_node, eth->netdev[index]);
}

void fe_os_link_random_address(struct mtk_eth *eth, int index)
{
	eth_hw_addr_random(eth->netdev[index]);
	dev_err(eth->dev, "generated random MAC address %pM\n", eth->netdev[index]);
}

bool fe_os_link_is_mtk_dsa(struct net_device *dev)
{
#if IS_ENABLED(CONFIG_NET_DSA)
	return netdev_uses_dsa(dev) && dev->dsa_ptr->tag_ops->proto == DSA_TAG_PROTO_MTK;
#else
	return false;
#endif
}

static_assert(MTK_MAX_DEVS == 3);

struct device_node *fe_os_link_sgmii_node(struct mtk_eth *eth, u32 index)
{
	return of_parse_phandle(eth->dev->of_node, "mediatek,sgmiisys", index);
}

void *fe_os_link_sgmii_regmap(struct device_node *node)
{
	return syscon_node_to_regmap(node);
}

bool fe_os_link_sgmii_swap(struct device_node *node)
{
	return of_property_read_bool(node, "mediatek,pnswap");
}

int fe_os_link_ptr_error(const void *p)
{
	return PTR_ERR_OR_ZERO(p);
}

int fe_os_link_sgmii_create(struct mtk_eth *eth, u32 index, struct regmap *map, bool swap)
{
	struct phylink_pcs *pcs;

	pcs = mtk_pcs_lynxi_create(eth->dev, map, eth->soc->ana_rgc3,
				  swap ? MTK_SGMII_FLAG_PN_SWAP : 0);
	if (IS_ERR(pcs))
		return PTR_ERR(pcs);
	eth->sgmii_pcs[index] = pcs;
	return 0;
}

void fe_os_link_sgmii_release(struct mtk_eth *eth, u32 index)
{
	mtk_pcs_lynxi_destroy(eth->sgmii_pcs[index]);
	eth->sgmii_pcs[index] = NULL;
}

/* Only filesystem/stack-facing accessors here: the scheduler policy is Rust. */
u32 fe_os_link_qtx_profile(struct mtk_eth *eth)
{
	if (!MTK_HAS_CAPS(eth->soc->caps, MTK_QDMA))
		return 0;
	return BIT(0) | (IS_ENABLED(CONFIG_SOC_MT7621) ? BIT(1) : 0) |
	       (mtk_is_netsys_v1(eth) ? BIT(2) : 0) |
	       (mtk_is_netsys_v3_or_greater(eth) && eth->soc->caps != MT7988_CAPS ? BIT(3) : 0);
}

u32 fe_os_link_qtx_register(struct mtk_eth *eth, u32 index)
{
	return eth->soc->reg_map->qdma.qtx_sch + MTK_QTX_OFFSET * index;
}

int fe_os_link_dsa_speed(struct notifier_block *n, unsigned long event, void *ptr,
		       struct mtk_eth **hw, u32 *index, u32 *speed, u32 *mac_speed)
{
	struct mtk_mac *mac = container_of(n, struct mtk_mac, device_notifier);
	struct net_device *dev = netdev_notifier_info_to_dev(ptr);
	struct ethtool_link_ksettings settings;
	struct net_device *lower;
	struct list_head *iter;

	if (event != NETDEV_CHANGE)
		return 0;
	netdev_for_each_lower_dev(dev, lower, iter) {
		if (netdev_priv(lower) != mac)
			continue;
		if (!dsa_user_dev_check(dev) || __ethtool_get_link_ksettings(dev, &settings))
			return 0;
		*hw = mac->hw;
		*index = dsa_port_from_netdev(dev)->index;
		*speed = settings.base.speed;
		*mac_speed = READ_ONCE(mac->speed);
		return 1;
	}
	return 0;
}

static_assert(NOTIFY_DONE == 0 && MTK_QDMA_NUM_QUEUES == 16);
static_assert(MTK_QTX_SCH_LEAKY_BUCKET_EN == BIT(30) &&
	      MTK_QTX_SCH_LEAKY_BUCKET_SIZE == GENMASK(29, 28) &&
	      MTK_QTX_SCH_MIN_RATE_EN == BIT(27));
static_assert(MTK_QTX_SCH_MIN_RATE_MAN == GENMASK(26, 20) &&
	      MTK_QTX_SCH_MIN_RATE_MAN_V3 == GENMASK(25, 19) &&
	      MTK_QTX_SCH_MIN_RATE_EXP == GENMASK(19, 16) &&
	      MTK_QTX_SCH_MIN_RATE_EXP_V3 == GENMASK(18, 16));
static_assert(MTK_QTX_SCH_MAX_RATE_EN == BIT(11) &&
	      MTK_QTX_SCH_MAX_RATE_EN_V3 == BIT(26) &&
	      MTK_QTX_SCH_MAX_RATE_MAN == GENMASK(10, 4) &&
	      MTK_QTX_SCH_MAX_RATE_MAN_V3 == GENMASK(9, 3) &&
	      MTK_QTX_SCH_MAX_RATE_EXP == GENMASK(3, 0) &&
	      MTK_QTX_SCH_MAX_RATE_EXP_V3 == GENMASK(2, 0) &&
	      MTK_QTX_SCH_MAX_RATE_WEIGHT == GENMASK(15, 12) &&
	      MTK_QTX_SCH_MAX_RATE_WEIGHT_V3 == GENMASK(15, 10));

/* Phylink interface bitmap and netdev field setup stay in the native kernel
 * layout. The Rust probe transaction owns acquisition and publication. */
static const struct phylink_mac_ops mtk_phylink_ops;
int fe_os_link_mac_id(struct mtk_eth *eth, struct device_node *node);
struct net_device *fe_os_link_alloc_mac(struct mtk_eth *eth, struct device_node *node, u32 id);
int fe_os_link_acquire_pcs(struct mtk_mac *mac, unsigned int which);
int fe_os_link_acquire_pextp(struct mtk_mac *mac);
int fe_os_link_acquire_stats(struct mtk_mac *mac);
int fe_os_link_create_phylink(struct net_device *dev, u32 interfaces);
int fe_os_link_publish_mac(struct net_device *dev);
void fe_os_link_drop_mac(struct net_device *dev);

int fe_os_link_mac_id(struct mtk_eth *eth, struct device_node *node)
{
	u32 id;
	int err = of_property_read_u32(node, "reg", &id);

	if (err) {
		dev_err(eth->dev, "missing mac id\n");
		return -EINVAL;
	}
	if (id >= MTK_MAX_DEVS) {
		dev_err(eth->dev, "%u is not a valid mac id\n", id);
		return -EINVAL;
	}
	if (eth->netdev[id]) {
		dev_err(eth->dev, "duplicate mac id found: %u\n", id);
		return -EINVAL;
	}
	return id;
}

struct net_device *fe_os_link_alloc_mac(struct mtk_eth *eth, struct device_node *node, u32 id)
{
	struct net_device *dev = alloc_etherdev_mqs(sizeof(struct mtk_mac),
			MTK_HAS_CAPS(eth->soc->caps, MTK_QDMA) ? MTK_QDMA_NUM_QUEUES : 1, 1);
	struct mtk_mac *mac;

	if (!dev) {
		dev_err(eth->dev, "alloc_etherdev failed\n");
		return NULL;
	}
	mac = netdev_priv(dev);
	mac->tx_lpi_enabled = true;
	mac->txidle_thd_ms = 1;
	mac->id = id;
	mac->hw = eth;
	mac->of_node = of_node_get(node);
	return dev;
}

int fe_os_link_acquire_pcs(struct mtk_mac *mac, unsigned int which)
{
	struct device *dev = mac->hw->dev;
	struct device_node *node = of_parse_phandle(mac->of_node, "pcs-handle", which);
	struct phylink_pcs *pcs;

	if (!node)
		return 0;
	pcs = which ? mtk_usxgmii_pcs_get(dev, node) : mtk_pcs_lynxi_get(dev, node);
	of_node_put(node);
	if (IS_ERR(pcs)) {
		if (PTR_ERR(pcs) != -EPROBE_DEFER)
			dev_err(dev, "cannot select %s PCS, error %ld\n",
				which ? "USXGMII" : "SGMII", PTR_ERR(pcs));
		return PTR_ERR(pcs);
	}

	if (which)
		mac->usxgmii_pcs = pcs;
	else
		mac->sgmii_pcs = pcs;
	return 0;
}

int fe_os_link_acquire_pextp(struct mtk_mac *mac)
{
	struct device *dev = mac->hw->dev;
	struct phy *phy;

	if (!mtk_is_netsys_v3_or_greater(mac->hw) || (!mac->sgmii_pcs && !mac->usxgmii_pcs))
		return 0;
	phy = devm_of_phy_optional_get(dev, mac->of_node, NULL);
	if (IS_ERR(phy)) {
		if (PTR_ERR(phy) != -EPROBE_DEFER)
			dev_err(dev, "cannot get PHY, error %ld\n", PTR_ERR(phy));
		return PTR_ERR(phy);
	}
	mac->pextp = phy;
	return 0;
}

int fe_os_link_acquire_stats(struct mtk_mac *mac)
{
	struct mtk_eth *eth = mac->hw;

	mac->hw_stats = devm_kzalloc(eth->dev, sizeof(*mac->hw_stats), GFP_KERNEL);
	if (!mac->hw_stats) {
		dev_err(eth->dev, "failed to allocate counter memory\n");
		return -ENOMEM;
	}
	spin_lock_init(&mac->hw_stats->stats_lock);
	u64_stats_init(&mac->hw_stats->syncp);
	mac->hw_stats->reg_offset = mac->id * (mtk_is_netsys_v3_or_greater(eth) ? 0x80 : 0x40);
	return 0;
}

int fe_os_link_create_phylink(struct net_device *dev, u32 interfaces)
{
	struct mtk_mac *mac = netdev_priv(dev);
	struct mtk_eth *eth = mac->hw;
	phy_interface_t phy_mode;
	struct phylink *phylink;
	int err = of_get_phy_mode(mac->of_node, &phy_mode);

	if (err) {
		dev_err(eth->dev, "incorrect phy-mode\n");
		return err;
	}
	/* mac config is not set */
	mac->interface = PHY_INTERFACE_MODE_NA;
	mac->speed = SPEED_UNKNOWN;

	mac->phylink_config.dev = &dev->dev;
	mac->phylink_config.type = PHYLINK_NETDEV;
	mac->phylink_config.mac_capabilities = MAC_ASYM_PAUSE | MAC_SYM_PAUSE |
		MAC_10 | MAC_100 | MAC_1000 | MAC_2500FD;

	if (interfaces & BIT(0)) {
		__set_bit(PHY_INTERFACE_MODE_MII, mac->phylink_config.supported_interfaces);
		__set_bit(PHY_INTERFACE_MODE_GMII, mac->phylink_config.supported_interfaces);
	}
	if (interfaces & BIT(1))
		phy_interface_set_rgmii(mac->phylink_config.supported_interfaces);
	if (interfaces & BIT(2))
		__set_bit(PHY_INTERFACE_MODE_TRGMII, mac->phylink_config.supported_interfaces);
	if (interfaces & BIT(3)) {
		__set_bit(PHY_INTERFACE_MODE_SGMII, mac->phylink_config.supported_interfaces);
		__set_bit(PHY_INTERFACE_MODE_1000BASEX, mac->phylink_config.supported_interfaces);
		__set_bit(PHY_INTERFACE_MODE_2500BASEX, mac->phylink_config.supported_interfaces);
	}
	if (interfaces & BIT(4)) {
		mac->phylink_config.mac_capabilities = MAC_ASYM_PAUSE | MAC_SYM_PAUSE | MAC_10000FD;
		phy_interface_zero(mac->phylink_config.supported_interfaces);
	} else if (interfaces & BIT(5)) {
		mac->phylink_config.mac_capabilities |= MAC_5000FD | MAC_10000FD;
		__set_bit(PHY_INTERFACE_MODE_5GBASER, mac->phylink_config.supported_interfaces);
		__set_bit(PHY_INTERFACE_MODE_10GBASER, mac->phylink_config.supported_interfaces);
		__set_bit(PHY_INTERFACE_MODE_USXGMII, mac->phylink_config.supported_interfaces);
	}
	if (interfaces & BIT(6))
		__set_bit(PHY_INTERFACE_MODE_INTERNAL, mac->phylink_config.supported_interfaces);

	phylink = phylink_create(&mac->phylink_config, of_fwnode_handle(mac->of_node),
				 phy_mode, &mtk_phylink_ops);
	if (IS_ERR(phylink))
		return PTR_ERR(phylink);
	mac->phylink = phylink;
	return 0;
}

int fe_os_link_publish_mac(struct net_device *dev)
{
	struct mtk_mac *mac = netdev_priv(dev);
	struct mtk_eth *eth = mac->hw;
	struct device_node *np = mac->of_node;
	int err;
	SET_NETDEV_DEV(dev, eth->dev);
	dev->watchdog_timeo = 5 * HZ;
	dev->netdev_ops = &mtk_netdev_ops;
	dev->base_addr = (unsigned long)eth->base;

	dev->hw_features = eth->soc->hw_features;
	if (eth->hwlro)
		dev->hw_features |= NETIF_F_LRO;

	dev->vlan_features = eth->soc->hw_features &
		~NETIF_F_HW_VLAN_CTAG_TX;
	dev->features |= eth->soc->hw_features;
	dev->ethtool_ops = &mtk_ethtool_ops;

	dev->irq = eth->irq[MTK_FE_IRQ_SHARED];
	dev->dev.of_node = np;

	if (MTK_HAS_CAPS(eth->soc->caps, MTK_SOC_MT7628))
		dev->max_mtu = MTK_MAX_RX_LENGTH - MTK_RX_ETH_HLEN;
	else
		dev->max_mtu = MTK_MAX_RX_LENGTH_2K - MTK_RX_ETH_HLEN;


	if (mtk_page_pool_enabled(eth))
		dev->xdp_features = NETDEV_XDP_ACT_BASIC | NETDEV_XDP_ACT_REDIRECT |
				    NETDEV_XDP_ACT_NDO_XMIT | NETDEV_XDP_ACT_NDO_XMIT_SG;
	if (MTK_HAS_CAPS(eth->soc->caps, MTK_QDMA)) {
		mac->device_notifier.notifier_call = mtk_device_event;
		err = register_netdevice_notifier(&mac->device_notifier);
		if (err)
			return err;
	}
	eth->mac[mac->id] = mac;
	eth->netdev[mac->id] = dev;
	return 0;
}

void fe_os_link_drop_mac(struct net_device *dev)
{
	struct mtk_mac *mac = netdev_priv(dev);
	struct device *parent = mac->hw->dev;

	if (mac->phylink)
		phylink_destroy(mac->phylink);
	if (mac->pextp)
		devm_phy_put(parent, mac->pextp);
	mtk_usxgmii_pcs_put(mac->usxgmii_pcs);
	mtk_pcs_lynxi_put(mac->sgmii_pcs);
	of_node_put(mac->of_node);
	if (mac->hw_stats)
		devm_kfree(parent, mac->hw_stats);
	free_netdev(dev);
}

/* Normalize kernel enum/layout data for Rust; no kernel struct is mirrored. */
struct mtk_mac *fe_os_link_from_config(struct phylink_config *);
u32 fe_os_link_interface(const struct phylink_link_state *);
u32 fe_os_link_current(struct mtk_mac *);
void fe_os_link_set_current(struct mtk_mac *, phy_interface_t);
u32 fe_os_link_mode(phy_interface_t);
u32 fe_os_link_mac_caps(struct mtk_mac *);
u32 fe_os_link_mac_id_value(struct mtk_mac *);
struct phylink_pcs *fe_os_link_pcs(struct mtk_mac *, u32);
void fe_os_link_phy_reset(struct mtk_mac *);
void fe_os_link_phy_mode(struct mtk_mac *, phy_interface_t);
void fe_os_link_sgmii_connect(struct mtk_mac *, bool);
u32 fe_os_link_mac_register(struct mtk_mac *, u32);
void fe_os_link_set_speed(struct mtk_mac *, int);
bool fe_os_link_eee_prepare(struct mtk_mac *, struct phy_device *, unsigned int);
u32 fe_os_link_eee_word(struct mtk_mac *);
void fe_os_link_settle(void);
void fe_os_link_ge_mode(struct mtk_mac *, u32);
void fe_os_link_trgmii_clock(struct mtk_mac *, bool, bool);
void fe_os_link_trgmii_pad(struct mtk_mac *);
void fe_os_link_bridge(struct mtk_mac *);
bool fe_os_link_mac_idle(struct mtk_mac *);
bool fe_os_link_inband(unsigned int);
void fe_os_link_schedule_reset(struct mtk_mac *);
void fe_os_link_bad_mode(struct mtk_mac *, phy_interface_t, int);
u32 fe_os_link_xgdm_select(void);

struct mtk_mac *fe_os_link_from_config(struct phylink_config *config)
{
	return container_of(config, struct mtk_mac, phylink_config);
}
u32 fe_os_link_interface(const struct phylink_link_state *state) { return state->interface; }
u32 fe_os_link_current(struct mtk_mac *mac) { return mac->interface; }
void fe_os_link_set_current(struct mtk_mac *mac, phy_interface_t mode) { mac->interface = mode; }
u32 fe_os_link_mac_id_value(struct mtk_mac *mac) { return mac->id; }

u32 fe_os_link_mode(phy_interface_t mode)
{
	u32 flags = mtk_interface_mode_is_xgmii(mode) ? BIT(8) : 0;

	switch (mode) {
	case PHY_INTERFACE_MODE_NA: return flags;
	case PHY_INTERFACE_MODE_INTERNAL: return flags | 1;
	case PHY_INTERFACE_MODE_MII: return flags | 2;
	case PHY_INTERFACE_MODE_GMII: return flags | 3;
	case PHY_INTERFACE_MODE_TRGMII: return flags | 4;
	case PHY_INTERFACE_MODE_RGMII: case PHY_INTERFACE_MODE_RGMII_ID:
	case PHY_INTERFACE_MODE_RGMII_TXID: case PHY_INTERFACE_MODE_RGMII_RXID:
		return flags | 5;
	case PHY_INTERFACE_MODE_SGMII: case PHY_INTERFACE_MODE_1000BASEX:
	case PHY_INTERFACE_MODE_2500BASEX:
		return flags | 6;
	case PHY_INTERFACE_MODE_5GBASER: case PHY_INTERFACE_MODE_10GBASER:
	case PHY_INTERFACE_MODE_USXGMII:
		return flags | 7;
	default: return flags | 255;
	}
}

u32 fe_os_link_mac_caps(struct mtk_mac *mac)
{
	u64 caps = mac->hw->soc->caps;

	return (MTK_HAS_CAPS(caps, MTK_SOC_MT7628) ? BIT(0) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_RGMII) ? BIT(1) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_GEPHY) ? BIT(2) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_USXGMII) ? BIT(3) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_2P5GPHY) ? BIT(4) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_GMAC1_TRGMII) ? BIT(5) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_TRGMII_MT7621_CLK) ? BIT(6) : 0);
}

struct phylink_pcs *fe_os_link_pcs(struct mtk_mac *mac, u32 kind)
{
	switch (kind) {
	case 0: return mac->hw->sgmii_pcs[MTK_HAS_CAPS(mac->hw->soc->caps, MTK_SHARED_SGMII) ? 0 : mac->id];
	case 1: return mac->sgmii_pcs;
	case 2: return mac->usxgmii_pcs;
	default: return NULL;
	}
}
void fe_os_link_phy_reset(struct mtk_mac *mac)
{
	if (mac->pextp)
		phy_reset(mac->pextp);
}
void fe_os_link_phy_mode(struct mtk_mac *mac, phy_interface_t mode)
{
	if (mac->pextp)
		phy_set_mode_ext(mac->pextp, PHY_MODE_ETHERNET, mode);
}
void fe_os_link_sgmii_connect(struct mtk_mac *mac, bool connect)
{
	u32 val = 0;

	if (!connect) {
		regmap_read(mac->hw->ethsys, ETHSYS_SYSCFG0, &val);
		mac->syscfg0 = val;
	}
	regmap_update_bits(mac->hw->ethsys, ETHSYS_SYSCFG0, SYSCFG0_SGMII_MASK,
			   connect ? mac->syscfg0 : ~(u32)SYSCFG0_SGMII_MASK);
}
u32 fe_os_link_mac_register(struct mtk_mac *mac, u32 reg)
{
	switch (reg) {
	case 0: return MTK_MAC_MCR(mac->id);
	case 1: return MTK_XGMAC_STS(mac->id);
	case 2: return MTK_XMAC_MCR(mac->id);
	case 3: return MTK_XMAC_LOGIC_RST(mac->hw, mac->id);
	case 4: return MTK_XMAC_CNT_CTRL(mac->id);
	case 5: return MTK_MAC_EEECR(mac->id);
	case 6: return MTK_GDMA_EG_CTRL(mac->id);
	case 7: return MTK_XGMAC_FORCE_LINK(mac->id); /* mask, not address */
	default: unreachable();
	}
}
void fe_os_link_set_speed(struct mtk_mac *mac, int speed) { WRITE_ONCE(mac->speed, speed); }
bool fe_os_link_eee_prepare(struct mtk_mac *mac, struct phy_device *phy, unsigned int mode)
{
	return mode == MLO_AN_PHY && phy && READ_ONCE(mac->tx_lpi_enabled) &&
	       phy_init_eee(phy, false) >= 0;
}
u32 fe_os_link_eee_word(struct mtk_mac *mac)
{
	lockdep_assert_held(&mac->hw->page_lock);
	if (!READ_ONCE(mac->tx_lpi_enabled))
		return 0;
	return FIELD_PREP(MAC_EEE_WAKEUP_TIME_1000, 17) |
	       FIELD_PREP(MAC_EEE_WAKEUP_TIME_100, 36) |
	       FIELD_PREP(MAC_EEE_LPI_TXIDLE_THD, READ_ONCE(mac->txidle_thd_ms));
}

void fe_os_link_settle(void) { mdelay(20); }
void fe_os_link_ge_mode(struct mtk_mac *mac, u32 mode)
{
	/* The two MACs have independent phylink state mutexes. Use the
	 * regmap lock for the shared word instead of separate read/write.
	 */
	regmap_update_bits(mac->hw->ethsys, ETHSYS_SYSCFG0,
			   SYSCFG0_GE_MODE(SYSCFG0_GE_MASK, mac->id),
			   SYSCFG0_GE_MODE(mode, mac->id));
}
void fe_os_link_trgmii_clock(struct mtk_mac *mac, bool mt7621, bool trgmii)
{
	struct mtk_eth *eth = mac->hw;
	int ret;

	if (mt7621) {
		regmap_update_bits(eth->ethsys, ETHSYS_CLKCFG0, ETHSYS_TRGMII_MT7621_MASK,
				   trgmii ? ETHSYS_TRGMII_MT7621_DDR_PLL : 0);
	} else if (trgmii) {
		mtk_w32(eth, TRGMII_MODE, INTF_MODE);
		ret = clk_set_rate(eth->clks[MTK_CLK_TRGPLL], 500000000);
		if (ret)
			dev_err(eth->dev, "Failed to set trgmii pll: %d\n", ret);
	} else {
		dev_err(eth->dev, "Missing PLL configuration, ethernet may not work\n");
	}
}
void fe_os_link_trgmii_pad(struct mtk_mac *mac)
{
	struct mtk_eth *eth = mac->hw;
	u32 i;

	for (i = 0; i < NUM_TRGMII_CTRL; i++)
		mtk_w32(eth, TD_DM_DRVP(8) | TD_DM_DRVN(8), TRGMII_TD_ODT(i));
	mtk_m32(eth, 0, RXC_RST | RXC_DQSISEL, TRGMII_RCK_CTRL);
	mtk_m32(eth, RXC_RST, 0, TRGMII_RCK_CTRL);
}
void fe_os_link_bridge(struct mtk_mac *mac)
{
	struct mtk_eth *eth = mac->hw;

	mtk_m32(eth, 0, MTK_XGMAC_FORCE_LINK(MTK_GMAC1_ID), MTK_XGMAC_STS(MTK_GMAC1_ID));
	mtk_m32(eth, GSWTX_IPG_MASK | GSWRX_IPG_MASK,
		(GSW_IPG_11 << GSWTX_IPG_SHIFT) | (GSW_IPG_11 << GSWRX_IPG_SHIFT), MTK_GSW_CFG);
}
bool fe_os_link_mac_idle(struct mtk_mac *mac)
{
	u32 mac_fsm = mtk_r32(mac->hw, MTK_MAC_FSM(mac->id));
	u32 gdm_fsm;

	if (mac->id == MTK_GMAC2_ID)
		gdm_fsm = mtk_r32(mac->hw, MTK_FE_GDM2_FSM);
	else if (mac->id == MTK_GMAC3_ID)
		gdm_fsm = mtk_r32(mac->hw, MTK_FE_GDM3_FSM);
	else
		return true;
	return (mac_fsm & 0xffff0000) == 0x01010000 && !(gdm_fsm & 0xffff0000);
}
bool fe_os_link_inband(unsigned int mode) { return phylink_autoneg_inband(mode); }
void fe_os_link_schedule_reset(struct mtk_mac *mac) { schedule_work(&mac->hw->pending_work); }
void fe_os_link_bad_mode(struct mtk_mac *mac, phy_interface_t interface, int reason)
{
	if (reason == 1)
		dev_err(mac->hw->dev, "In-band mode not supported in non-SerDes modes!\n");
	else if (reason == 0)
		dev_err(mac->hw->dev, "mtk_mac_config: GMAC%d mode %s not supported!\n",
			mac->id, phy_modes(interface));
	else
		dev_err(mac->hw->dev, "mtk_mac_config: GMAC%d mode %s err: %d!\n",
			mac->id, phy_modes(interface), reason);
}
u32 fe_os_link_xgdm_select(void) { return MTK_GDMA_XGDM_SEL; }

static_assert(DUPLEX_FULL == 1 && MTK_GMAC1_ID == 0 && MTK_GMAC3_ID == 2);
static_assert((MAC_MCR_TX_EN | MAC_MCR_RX_EN | MAC_MCR_FORCE_LINK) == 0x6001);
static_assert((MAC_MCR_IPG_CFG | MAC_MCR_FORCE_MODE | MAC_MCR_BACKOFF_EN |
	       MAC_MCR_BACKPR_EN | MAC_MCR_RX_FIFO_CLR_DIS) == 0x59300);
static_assert(MAC_MCR_SPEED_100 == 4 && MAC_MCR_SPEED_1000 == 8 &&
	      MAC_MCR_FORCE_DPX == 2 && MAC_MCR_FORCE_TX_FC == 16 &&
	      MAC_MCR_FORCE_RX_FC == 32 && (MAC_MCR_EEE100M | MAC_MCR_EEE1G) == 0xc0);
static_assert(XMAC_LOGIC_RST == 1 && XMAC_GLB_CNTCLR == 1 &&
	      XMAC_MCR_FORCE_TX_FC == 32 && XMAC_MCR_FORCE_RX_FC == 16 &&
	      XMAC_MCR_TRX_DISABLE == 15);

struct phylink_pcs *fe_link_select_pcs(struct phylink_config *, phy_interface_t);
void fe_link_mac_config(struct phylink_config *, unsigned int, const struct phylink_link_state *);
int fe_link_mac_prepare(struct phylink_config *, unsigned int, phy_interface_t);
int fe_link_mac_finish(struct phylink_config *, unsigned int, phy_interface_t);
void fe_link_mac_down(struct phylink_config *, unsigned int, phy_interface_t);
void fe_link_mac_up(struct phylink_config *, struct phy_device *, unsigned int,
		   phy_interface_t, int, int, bool, bool);

static const struct phylink_mac_ops mtk_phylink_ops = {
	.mac_select_pcs = fe_link_select_pcs,
	.mac_config = fe_link_mac_config,
	.mac_prepare = fe_link_mac_prepare,
	.mac_finish = fe_link_mac_finish,
	.mac_link_down = fe_link_mac_down,
	.mac_link_up = fe_link_mac_up,
};

u32 fe_os_link_interface_caps(struct mtk_mac *mac);
bool fe_os_link_is_ddr2(struct mtk_mac *mac);

u32 fe_os_link_interface_caps(struct mtk_mac *mac)
{
	const struct mtk_soc_data *soc = mac->hw->soc;
	const u64 caps = soc->caps;

	return (soc->disable_pll_modes ? BIT(0) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_RGMII) ? BIT(1) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_TRGMII) ? BIT(2) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_GMAC1_TRGMII) ? BIT(3) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_TRGMII_MT7621_CLK) ? BIT(4) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_SGMII) ? BIT(5) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_ESW) ? BIT(6) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_USXGMII) ? BIT(7) : 0) |
	       (MTK_HAS_CAPS(caps, MTK_2P5GPHY) ? BIT(8) : 0);
}

bool fe_os_link_is_ddr2(struct mtk_mac *mac)
{
	u32 val = 0;

	regmap_read(mac->hw->ethsys, ETHSYS_SYSCFG, &val);
	return val & SYSCFG_DRAM_TYPE_DDR2;
}
