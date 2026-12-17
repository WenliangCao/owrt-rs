// SPDX-License-Identifier: GPL-2.0-only
/* Linux clock, reset, delayed work and pinctrl bindings. */
#include "fe.h"
#include "hw.h"

static_assert(ETHSYS_RSTCTRL == 0x34 && RSTCTRL_FE == BIT(6) && RSTCTRL_ETH == BIT(23));
static_assert(ETHSYS_FE_RST_CHK_IDLE_EN == 0x28 && ETHSYS_DMA_AG_MAP == 0x408);
static_assert(MTK_FE_INT_ENABLE == 12 && MTK_FE_INT_GRP == 0x20);
static_assert(MTK_FE_LINK_DOWN_P(PSE_PPE0_PORT) == BIT(11));
static_assert(MTK_FE_LINK_DOWN_P(PSE_PPE1_PORT) == BIT(12));
static_assert(MTK_FE_LINK_DOWN_P(PSE_PPE2_PORT) == BIT(4));

bool fe_os_init_bit(struct mtk_eth *eth, bool set)
{
	return set ? test_and_set_bit(MTK_HW_INIT, &eth->state) :
		     test_and_clear_bit(MTK_HW_INIT, &eth->state);
}

int fe_os_pm(struct mtk_eth *eth, bool on)
{
	int err;

	if (!on) {
		pm_runtime_put_sync(eth->dev);
		pm_runtime_disable(eth->dev);
		return 0;
	}
	pm_runtime_enable(eth->dev);
	err = pm_runtime_resume_and_get(eth->dev);
	if (err < 0)
		pm_runtime_disable(eth->dev);
	return err;
}

int fe_os_clock(struct mtk_eth *eth, u32 index, bool on)
{
	if (on)
		return clk_prepare_enable(eth->clks[index]);
	clk_disable_unprepare(eth->clks[index]);
	return 0;
}

bool fe_os_coherent(struct mtk_eth *eth)
{
	return of_dma_is_coherent(eth->dma_dev->of_node);
}

struct regmap *fe_os_ethsys(struct mtk_eth *eth) { return eth->ethsys; }
struct regmap *fe_os_pins(struct mtk_eth *eth) { return eth->pctl; }

int fe_os_device_reset(struct mtk_eth *eth)
{
	int err = device_reset(eth->dev);

	if (err)
		dev_err(eth->dev, "MAC reset failed!\n");
	return err;
}

int fe_os_update(struct regmap *map, u32 offset, u32 mask, u32 value)
{
	return regmap_update_bits(map, offset, mask, value);
}

int fe_os_wait_reset(struct mtk_eth *eth)
{
	u32 value;
	int err = regmap_read_poll_timeout_atomic(eth->ethsys, ETHSYS_RSTCTRL,
						 value, value & RSTCTRL_FE, 1, 1000);

	if (err)
		dev_err(eth->dev, "warm reset failed\n");
	return err;
}

void fe_os_reset_failed(struct mtk_eth *eth, int stage, u32 value, u32 bits)
{
	dev_err(eth->dev, "warm reset stage%d failed %08x (%08x)\n", stage, value, bits);
}

void fe_os_delay_us(u32 us) { udelay(us); }
void fe_os_delay_ms(u32 ms) { mdelay(ms); }
void fe_os_usleep(u32 min, u32 max) { usleep_range(min, max); }

void fe_os_restore_pins(struct mtk_eth *eth)
{
	struct dev_pin_info *pins = eth->dev->pins;

	if (pins)
		pinctrl_select_state(pins->p, pins->default_state);
}

struct mtk_eth *fe_os_monitor_owner(struct work_struct *work)
{
	return container_of(to_delayed_work(work), struct mtk_eth, reset.monitor_work);
}

struct mtk_eth *fe_os_reset_owner(struct work_struct *work)
{
	return container_of(work, struct mtk_eth, pending_work);
}

void fe_os_recovery_result(struct mtk_eth *eth, int status)
{
	ASSERT_RTNL();
	eth->fe_recovery_failed = status != 0;
	if (status)
		dev_err_ratelimited(eth->dev, "FE reset failed (%d); DMA blocked until a successful reset\n", status);
}

void fe_os_monitor_start(struct mtk_eth *eth)
{
	/* cancel_delayed_work_sync joins the monitor before changing the
	 * recovery latch. Don't poll a partially configured device.
	 */
	if (!eth->fe_recovery_failed)
		schedule_delayed_work(&eth->reset.monitor_work, MTK_DMA_MONITOR_TIMEOUT);
}

void fe_os_monitor_pause(struct mtk_eth *eth)
{
	cancel_delayed_work_sync(&eth->reset.monitor_work);
}

void fe_os_reset_request(struct mtk_eth *eth)
{
	schedule_work(&eth->pending_work);
}

bool fe_os_resetting(struct mtk_eth *eth)
{
	return test_bit(MTK_RESETTING, &eth->state);
}

void fe_os_reset_bit(struct mtk_eth *eth, bool set)
{
	if (set)
		set_bit(MTK_RESETTING, &eth->state);
	else
		clear_bit(MTK_RESETTING, &eth->state);
}

void fe_os_timeout(struct mtk_eth *eth, struct net_device *dev)
{
	dev->stats.tx_errors++;
	netif_err(eth, tx_err, dev, "transmit timed out\n");
}

void fe_os_dump_title(const char *name)
{
	pr_info("\n==================== %s ====================\n", name);
}

void fe_os_dump_page(u32 page) { pr_info("\nQDMA PAGE:%x ", page); }

void fe_os_dump_line(u32 address, u32 a, u32 b, u32 c, u32 d)
{
	pr_info("0x%08x: %08x %08x %08x %08x\n", address, a, b, c, d);
}

/* No mutable Rust references to a live work_struct, bitfield or counter. */
void fe_os_hang_read(struct mtk_eth *eth, u32 *idx, u8 *counts)
{
	*idx = eth->reset.wdidx;
	counts[0] = eth->reset.wdma_hang_count;
	counts[1] = eth->reset.qdma_hang_count;
	counts[2] = eth->reset.adma_hang_count;
}

void fe_os_hang_write(struct mtk_eth *eth, u32 idx, const u8 *counts)
{
	eth->reset.wdidx = idx;
	eth->reset.wdma_hang_count = counts[0];
	eth->reset.qdma_hang_count = counts[1];
	eth->reset.adma_hang_count = counts[2];
}

#if !defined(FE_WED_HANDSHAKE) && IS_ENABLED(CONFIG_NET_MEDIATEK_SOC_WED)
void fe_wed_bind_lock(void);
void fe_wed_bind_unlock(void);
#endif

void fe_os_wed_lock(void)
{
#ifdef FE_WED_HANDSHAKE
	mtk_wed_bind_lock();
#elif IS_ENABLED(CONFIG_NET_MEDIATEK_SOC_WED)
	fe_wed_bind_lock();
#endif
}

void fe_os_wed_unlock(void)
{
#ifdef FE_WED_HANDSHAKE
	mtk_wed_bind_unlock();
#elif IS_ENABLED(CONFIG_NET_MEDIATEK_SOC_WED)
	fe_wed_bind_unlock();
#endif
}

bool fe_os_wed_handshake(void)
{
	return IS_ENABLED(FE_WED_HANDSHAKE);
}

int fe_os_wed_reset(void)
{
#ifdef FE_WED_HANDSHAKE
	return mtk_wed_fe_reset();
#else
	mtk_wed_fe_reset();
	return 0;
#endif
}

void fe_os_wed_complete(void) { mtk_wed_fe_reset_complete(); }
