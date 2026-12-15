// SPDX-License-Identifier: GPL-2.0-only
/* Linux MMIO primitives and typed access to the WLAN callback table. */
#include <linux/dma-mapping.h>
#include <linux/firmware.h>
#include <linux/iopoll.h>
#include <linux/of_address.h>
#include <linux/platform_device.h>
#include "../mtk_wed.h"
#include "../mtk_wed_wo.h"
#include "wo/bridge.h"
#include "bridge.h"

#define GET(type, name, expression) \
	type wed_linux_##name(struct mtk_wed_device *d); \
	type wed_linux_##name(struct mtk_wed_device *d) { return (expression); }
GET(u32, version, d->version)
GET(u32, index, d->hw->index)
GET(bool, rx_capable, mtk_wed_get_rx_capa(d))
GET(bool, hw_rro, d->wlan.hw_rro)
GET(bool, init_done, READ_ONCE(d->init_done))
GET(int, flow_id, d->hw->flow_id)
GET(u32, flows, READ_ONCE(d->hw->num_flows))
GET(bool, pcie, d->wlan.bus_type == MTK_WED_BUS_PCIE)
GET(u64, time_us, ktime_to_us(ktime_get()))
GET(u32, rx_ring_size, d->wlan.ax_rx_ring_size ?: 1536)
GET(bool, wo_present, d->hw->wed_wo != NULL)
GET(bool, wo_stop_cpu, mtk_wed_wo_stop_cpu(d->hw->wed_wo))
GET(int, wo_init, mtk_wed_wo_init(d->hw))
GET(int, error, mtk_wed_device_error(d))
GET(bool, can_offload, d->wlan.offload_enable && d->wlan.offload_disable)
GET(int, enable_offload, d->wlan.offload_enable(d))

void wed_linux_set_running(struct mtk_wed_device *d, bool value)
{
	WRITE_ONCE(d->running, value);
}

void wed_linux_set_init_done(struct mtk_wed_device *d, bool value)
{
	WRITE_ONCE(d->init_done, value);
}

void wed_linux_set_flows(struct mtk_wed_device *d, u32 value)
{
	WRITE_ONCE(d->hw->num_flows, value);
}

void wed_linux_set_error(struct mtk_wed_device *d, int error)
{
	WRITE_ONCE(d->last_error, error);
}

void wed_linux_warn(struct mtk_wed_device *d, const char *text)
{
	int err = mtk_wed_device_error(d);

	if (err)
		dev_warn_ratelimited(d->dev, "%s (%d)\n", text, err);
	else
		dev_err_ratelimited(d->dev, "%s\n", text);
}

void wed_linux_disable_offload(struct mtk_wed_device *d)
{
	if (d->wlan.offload_disable)
		d->wlan.offload_disable(d);
}

void wed_linux_wo_deinit(struct mtk_wed_device *d)
{
	mtk_wed_wo_deinit(d->hw);
}

int wed_linux_send(struct mtk_wed_device *d, u32 cmd, const void *data, int len, bool wait)
{
	return mtk_wed_mcu_send_msg(d->hw->wed_wo, MTK_WED_MODULE_ID_WO,
				    cmd, data, len, wait);
}

void wed_linux_revision(struct mtk_wed_device *d, u32 value)
{
	d->rev_id = value;
}

void wed_linux_syscon(struct mtk_wed_device *d, bool active)
{
	struct mtk_wed_hw *hw = d->hw;

	if (hw->hifsys && (active || (wed_linux_pcie(d) &&
				      of_dma_is_coherent(d->wlan.pci_dev->dev.of_node))))
		regmap_update_bits(hw->hifsys, HIFSYS_DMA_AG_MAP, BIT(hw->index),
				   active ? 0 : BIT(hw->index));
}

void wed_linux_sleep_us(struct mtk_wed_device *d, u32 min, u32 max)
{
	usleep_range(min, max);
}

u32 wed_linux_read(struct mtk_wed_device *d, u32 reg)
{
	u32 val = 0;

	regmap_read(d->hw->regs, reg, &val);
	return val;
}

void wed_linux_write(struct mtk_wed_device *d, u32 reg, u32 value)
{
	wed_w32(d, reg, value);
}

void wed_linux_update(struct mtk_wed_device *d, u32 reg, u32 mask, u32 value)
{
	regmap_update_bits(d->hw->regs, reg, mask | value, value);
}

void wed_linux_mirror_write(struct mtk_wed_device *d, u32 reg, u32 value)
{
	if (d->hw->mirror)
		regmap_write(d->hw->mirror, reg, value);
}

/* The largest WDMA offset in this generation is WRBK_SIDX_CFG. */
static bool wdma_reg(u32 reg)
{
	return !(reg & 3) && reg <= MTK_WDMA_WRBK_SIDX_CFG;
}

u32 wed_linux_wdma_read(struct mtk_wed_device *d, u32 reg)
{
	return wdma_reg(reg) ? wdma_r32(d, reg) : 0;
}

void wed_linux_wdma_write(struct mtk_wed_device *d, u32 reg, u32 value)
{
	if (wdma_reg(reg))
		wdma_w32(d, reg, value);
}

bool wed_linux_poll(struct mtk_wed_device *d, u32 reg, u32 mask, u32 value, u32 delay, u32 timeout)
{
	u32 val;

	return timeout && !regmap_read_poll_timeout(d->hw->regs, reg, val,
						     (val & mask) == value, delay, timeout);
}

bool wed_linux_wdma_poll(struct mtk_wed_device *d, u32 reg, u32 mask, u32 value, u32 delay, u32 timeout)
{
	u32 val;

	return timeout && wdma_reg(reg) &&
		!readl_poll_timeout(d->hw->wdma + reg, val, (val & mask) == value, delay, timeout);
}

u32 wed_linux_wifi_read(struct mtk_wed_device *d, u32 reg)
{
	if (reg != d->wlan.wpdma_rx_glo - d->wlan.phy_base || !d->wlan.wpdma_rx_glo)
		return 0;
	return readl(d->wlan.base + reg);
}

void wed_linux_wifi_write(struct mtk_wed_device *d, u32 reg, u32 value)
{
	if (reg == d->wlan.wpdma_rx_glo - d->wlan.phy_base && d->wlan.wpdma_rx_glo)
		writel(value, d->wlan.base + reg);
}

int wed_linux_prepare(struct mtk_wed_device *d)
{
	struct resource *res;
	u32 glo = d->wlan.wpdma_rx_glo;

	if (glo) {
		res = wed_linux_pcie(d) ? &d->wlan.pci_dev->resource[0] :
			platform_get_resource(d->wlan.platform_dev, IORESOURCE_MEM, 0);
		if (!res || !d->wlan.base || (glo & 3) || res->start != d->wlan.phy_base ||
		    glo < res->start || (u64)glo + 3 > res->end)
			return -EINVAL;
	}
	return dma_set_mask_and_coherent(d->hw->dev, DMA_BIT_MASK(32));
}
