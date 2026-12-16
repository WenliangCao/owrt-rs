# SPDX-License-Identifier: GPL-2.0-only
# Reject compiler runtime, unwinding, panic stubs and unforeseen kernel imports.
$NF ~ /^fe_os_[a-z0-9_]+$/ { next }
$NF ~ /^mtk_(r32|w32|eth_offload_init)$/ { next }
$NF ~ /^mtk_gmac_(2p5gphy|gephy|rgmii|sgmii|usxgmii)_path_setup$/ { next }
$NF ~ /^mtk_ppe_(deinit|prepare_reset|start|stop|update_mtu)$/ { next }
$NF ~ /^phylink_(disconnect_phy|start|stop|mii_ioctl)$/ { next }
$NF ~ /^phylink_ethtool_((get|set)_(eee|pauseparam)|ksettings_(get|set)|nway_reset)$/ { next }
$NF ~ /^(memcpy|memcmp|memset|memmove|msleep|regmap_write|regmap_read)$/ { next }
$NF ~ /^(napi_enable|napi_disable|napi_schedule_prep|__napi_schedule)$/ { next }
$NF ~ /^(rtnl_lock|rtnl_unlock|dev_close|dev_open|bpf_prog_put|mdiobus_unregister|eth_mac_addr)$/ { next }
{ print; bad=1 }
END { exit !NR || bad }
