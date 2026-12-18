#!/usr/bin/env python3
"""Emit exact C MAC drain/LRO list functions with small Linux ABI doubles."""

import pathlib
import re
import sys

source = pathlib.Path(sys.argv[1]).read_text()

def function(name):
    start = re.search(r"^(?:static )?(?:void|int) " + name + r"\(", source, re.M)
    if start is None:
        raise ValueError(f"{name} missing from reference")
    return source[start.start():source.index("\n}", start.end()) + 2]

print(r"""
#include <errno.h>
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
typedef uint32_t u32;
typedef uint64_t u64;
#define MTK_SOC_MT7628 1
#define MTK_HAS_CAPS(caps, mask) ((caps) & (mask))
#define MT7628_SDM_TPCNT 0xd00
#define MT7628_SDM_TBCNT 0xd04
#define MT7628_SDM_RPCNT 0xd08
#define MT7628_SDM_RBCNT 0xd0c
#define MT7628_SDM_CS_ERR 0xd10
#define MTK_MAX_LRO_IP_CNT 2
struct mtk_hw_stats {
    u64 tx_bytes, tx_packets, tx_skip, tx_collisions, rx_bytes, rx_packets;
    u64 rx_overflow, rx_fcs_errors, rx_short_errors, rx_long_errors;
    u64 rx_checksum_errors, rx_flow_control_packets;
    unsigned reg_offset, syncp;
};
struct mtk_reg_map { unsigned gdm1_cnt; };
struct mtk_soc_data { const struct mtk_reg_map *reg_map; int caps; };
struct mtk_eth { const struct mtk_soc_data *soc; int rev; };
struct mtk_mac {
    struct mtk_hw_stats *hw_stats;
    struct mtk_eth *hw;
    u32 hwlro_ip[2];
};
struct net_device { struct mtk_mac priv; };
struct ethtool_rxnfc { int rule_cnt; };
static struct mtk_mac *netdev_priv(struct net_device *dev) { return &dev->priv; }
static int mtk_is_netsys_v3_or_greater(struct mtk_eth *eth) { return eth->rev >= 3; }
static u32 mtk_r32(struct mtk_eth *eth, u32 addr) {
    (void)eth;
    printf("%x ", addr);
    return 0xffffffffu - addr;
}
static void u64_stats_update_begin(unsigned *sync) { ++*sync; }
static void u64_stats_update_end(unsigned *sync) { ++*sync; }
""")
for name in ("mtk_stats_update_mac", "mtk_hwlro_get_fdir_all"):
    print(function(name))
print(r"""
int main(void)
{
    for (int rev = 0; rev < 4; rev++) {
        struct mtk_reg_map reg = { .gdm1_cnt = 0x2000 };
        struct mtk_soc_data soc = { .reg_map = &reg, .caps = !rev };
        struct mtk_eth eth = { .soc = &soc, .rev = rev };
        struct mtk_hw_stats counters = { .reg_offset = 0x400 };
        struct mtk_mac mac = { .hw_stats = &counters, .hw = &eth };
        mtk_stats_update_mac(&mac);
#define C(name) printf("%" PRIx64 " ", counters.name)
        printf("| ");
        C(tx_bytes); C(tx_packets); C(tx_skip); C(tx_collisions); C(rx_bytes);
        C(rx_packets); C(rx_overflow); C(rx_fcs_errors); C(rx_short_errors);
        C(rx_long_errors); C(rx_checksum_errors); C(rx_flow_control_packets);
        puts("");
    }
    for (unsigned mask = 0; mask < 4; mask++) {
        for (int capacity = 0; capacity < 4; capacity++) {
            struct net_device dev = { .priv.hwlro_ip = { mask & 1, mask & 2 } };
            struct ethtool_rxnfc cmd = { .rule_cnt = capacity };
            u32 locations[] = {99, 99};
            int result = mtk_hwlro_get_fdir_all(&dev, &cmd, locations);
            printf("%d %d %u %u\n", result, cmd.rule_cnt, locations[0], locations[1]);
        }
    }
}
""")
