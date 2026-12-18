// SPDX-License-Identifier: GPL-2.0-only
/* Linux bindings for the WED sequencer. The caller holds a live attachment. */
#include <linux/mfd/syscon.h>
#include "../../mtk_eth_soc.h"
#include "../../mtk_wed.h"

static_assert(MTK_WED_RX_QUEUES == 2 && MTK_WED_RX_PAGE_QUEUES == 3);

/* Only project initialized scalars. No mirror of struct mtk_wed_device in Rust. */
#define WED_HW_GET(name, member)                                      \
	u32 wed_rs_hw_##name(const struct mtk_wed_device *d);         \
	u32 wed_rs_hw_##name(const struct mtk_wed_device *d)          \
	{                                                             \
		return (u32)d->member;                                \
	}

WED_HW_GET(wdma_base, hw->wdma_phy)
WED_HW_GET(pcie_base, hw->pcie_base)
WED_HW_GET(tx_bm_reg, hw->soc->regmap.tx_bm_tkid)
WED_HW_GET(rx_reg0, hw->soc->regmap.wpdma_rx_ring[0])
WED_HW_GET(rx_reg1, hw->soc->regmap.wpdma_rx_ring[1])
WED_HW_GET(tx_bm_addr, tx_buf_ring.desc_phys)
WED_HW_GET(tx_bm_size, tx_buf_ring.size)
WED_HW_GET(rx_bm_addr, rx_buf_ring.desc_phys)
WED_HW_GET(pg_bm_addr, hw_rro.desc_phys)
WED_HW_GET(miod_addr, rro.miod_phys)
WED_HW_GET(fdbk_addr, rro.fdbk_phys)
WED_HW_GET(rroq_addr, rro.ring.desc_phys)
WED_HW_GET(device_id, wlan.id)
WED_HW_GET(msi, wlan.msi)
WED_HW_GET(wcid_512, wlan.wcid_512)
WED_HW_GET(token_start, wlan.token_start)
WED_HW_GET(nbuf, wlan.nbuf)
WED_HW_GET(rx_npkt, wlan.rx_npkt)
WED_HW_GET(rx_size, wlan.rx_size)
WED_HW_GET(phy_base, wlan.phy_base)
WED_HW_GET(wpdma_phys, wlan.wpdma_phys)
WED_HW_GET(wpdma_int, wlan.wpdma_int)
WED_HW_GET(wpdma_mask, wlan.wpdma_mask)
WED_HW_GET(wpdma_tx, wlan.wpdma_tx)
WED_HW_GET(wpdma_txfree, wlan.wpdma_txfree)
WED_HW_GET(wpdma_rx_glo, wlan.wpdma_rx_glo)
WED_HW_GET(wpdma_rx0, wlan.wpdma_rx[0])
WED_HW_GET(wpdma_rx1, wlan.wpdma_rx[1])
WED_HW_GET(wpdma_rro0, wlan.wpdma_rx_rro[0])
WED_HW_GET(wpdma_rro1, wlan.wpdma_rx_rro[1])
WED_HW_GET(wpdma_rx_pg, wlan.wpdma_rx_pg)
WED_HW_GET(tx_irq0, wlan.tx_tbit[0])
WED_HW_GET(tx_irq1, wlan.tx_tbit[1])
WED_HW_GET(txfree_irq, wlan.txfree_tbit)
WED_HW_GET(rx_irq0, wlan.rx_tbit[0])
WED_HW_GET(rx_irq1, wlan.rx_tbit[1])
WED_HW_GET(rro_irq0, wlan.rro_rx_tbit[0])
WED_HW_GET(rro_irq1, wlan.rro_rx_tbit[1])
WED_HW_GET(pg_irq0, wlan.rx_pg_tbit[0])
WED_HW_GET(pg_irq1, wlan.rx_pg_tbit[1])
WED_HW_GET(pg_irq2, wlan.rx_pg_tbit[2])
WED_HW_GET(amsdu_max_len, wlan.amsdu_max_len)
WED_HW_GET(amsdu_max_subframes, wlan.amsdu_max_subframes)
WED_HW_GET(ack_sn_addr, wlan.ind_cmd.ack_sn_addr)
WED_HW_GET(window_size, wlan.ind_cmd.win_size)
WED_HW_GET(particular_sid, wlan.ind_cmd.particular_sid)
WED_HW_GET(particular_addr, wlan.ind_cmd.particular_se_phys)
WED_HW_GET(session_groups, wlan.ind_cmd.se_group_nums)

int wed_rs_hw_write_reset(struct mtk_wed_device *d, u32 mask);
int wed_rs_hw_read_reset(struct mtk_wed_device *d, u32 *value);
bool wed_rs_hw_enable_pcie(struct mtk_wed_device *d, u32 mask);
u64 wed_rs_hw_element(struct mtk_wed_device *d, u8 idx);
bool wed_rs_hw_amsdu(struct mtk_wed_device *d, u32 idx, u32 *addr);
void wed_rs_hw_irq_error(struct mtk_wed_device *d, u32 status);
void wed_rs_hw_timeout(struct mtk_wed_device *d, u32 kind, u32 idx);
struct mtk_wed_ring *wed_rs_hw_ring(struct mtk_wed_device *d, u32 kind, u32 idx);
void wed_rs_hw_bind(struct mtk_wed_ring *ring, void __iomem *wpdma);
void wed_rs_hw_publish(struct mtk_wed_ring *ring);
bool wed_rs_hw_configured(struct mtk_wed_ring *ring);
u32 wed_rs_hw_wpdma_read(struct mtk_wed_ring *ring, u32 offset);

int wed_rs_hw_write_reset(struct mtk_wed_device *d, u32 mask)
{
	return regmap_write(d->hw->regs, MTK_WED_RESET, mask);
}

int wed_rs_hw_read_reset(struct mtk_wed_device *d, u32 *value)
{
	return regmap_read(d->hw->regs, MTK_WED_RESET, value);
}

bool wed_rs_hw_enable_pcie(struct mtk_wed_device *d, u32 mask)
{
	struct device_node *np = d->hw->eth->dev->of_node;
	struct regmap *map = syscon_regmap_lookup_by_phandle(np, "mediatek,wed-pcie");

	if (IS_ERR(map))
		return false;
	regmap_update_bits(map, 0, mask, mask);
	return true;
}

u64 wed_rs_hw_element(struct mtk_wed_device *d, u8 idx)
{
	static_assert(ARRAY_SIZE(d->wlan.ind_cmd.addr_elem_phys) > U8_MAX);
	return d->wlan.ind_cmd.addr_elem_phys[idx];
}

bool wed_rs_hw_amsdu(struct mtk_wed_device *d, u32 idx, u32 *addr)
{
	if (!d->hw->wed_amsdu)
		return false;
	*addr = d->hw->wed_amsdu[idx].txd_phy;
	return true;
}

void wed_rs_hw_irq_error(struct mtk_wed_device *d, u32 status)
{
	if (net_ratelimit())
		pr_err("mtk_wed%d: error status=%08x\n", d->hw->index, status);
}

void wed_rs_hw_timeout(struct mtk_wed_device *d, u32 kind, u32 idx)
{
	struct device *dev = d->hw->dev;

	switch (kind) {
	case 0:
		dev_err(dev, "rx_ring(%d) dma enable failed\n", idx);
		break;
	case 1:
		dev_err(dev, "rx_rro_ring(%d) initialization failed\n", idx);
		break;
	case 2:
		dev_err(dev, "rx_page_ring(%d) initialization failed\n", idx);
		break;
	case 3:
		dev_err(dev, "session(%d) initialization failed\n", idx);
		break;
	}
}

/* kind matches hw::abi::Queue. Indices are rejected before taking addresses. */
struct mtk_wed_ring *wed_rs_hw_ring(struct mtk_wed_device *d, u32 kind, u32 idx)
{
	switch (kind) {
	case 0:
		return idx < ARRAY_SIZE(d->rx_ring) ? &d->rx_ring[idx] : NULL;
	case 1:
		return idx < ARRAY_SIZE(d->rx_rro_ring) ? &d->rx_rro_ring[idx] : NULL;
	case 2:
		return idx < ARRAY_SIZE(d->rx_page_ring) ? &d->rx_page_ring[idx] : NULL;
	case 3:
		return idx ? NULL : &d->ind_cmd_ring;
	default:
		return NULL;
	}
}

void wed_rs_hw_bind(struct mtk_wed_ring *ring, void __iomem *wpdma)
{
	WRITE_ONCE(ring->wpdma, wpdma);
}

void wed_rs_hw_publish(struct mtk_wed_ring *ring)
{
	WRITE_ONCE(ring->flags, ring->flags | MTK_WED_RING_CONFIGURED);
}

bool wed_rs_hw_configured(struct mtk_wed_ring *ring)
{
	return ring->wpdma && (ring->flags & MTK_WED_RING_CONFIGURED);
}

u32 wed_rs_hw_wpdma_read(struct mtk_wed_ring *ring, u32 offset)
{
	return readl(ring->wpdma + offset);
}
