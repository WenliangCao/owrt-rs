/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef MTK_WED_RS_BRIDGE_H
#define MTK_WED_RS_BRIDGE_H

/* Linux calls into Rust via the original typed ops table. */
struct wed_slots {
	u8 version[3], unavailable;
};
int wed_rs_assign(struct wed_slots slots, int domain, u32 generation);
int wed_rs_attach(struct mtk_wed_device *dev);
void wed_rs_detach(struct mtk_wed_device *dev);
void wed_rs_start(struct mtk_wed_device *dev, u32 mask);
void wed_rs_stop(struct mtk_wed_device *dev);
void wed_rs_reset_dma(struct mtk_wed_device *dev);
u32 wed_rs_irq_get(struct mtk_wed_device *dev, u32 mask);
void wed_rs_irq_set_mask(struct mtk_wed_device *dev, u32 mask);
int wed_rs_tx_ring_setup(struct mtk_wed_device *dev, int i, void __iomem *regs, bool reset);
int wed_rs_rx_ring_setup(struct mtk_wed_device *dev, int i, void __iomem *regs, bool reset);
int wed_rs_txfree_ring_setup(struct mtk_wed_device *dev, void __iomem *regs);
void wed_rs_start_hw_rro(struct mtk_wed_device *dev, u32 mask, bool reset);
void wed_rs_rro_rx_ring_setup(struct mtk_wed_device *dev, int i, void __iomem *regs);
void wed_rs_msdu_pg_rx_ring_setup(struct mtk_wed_device *dev, int i, void __iomem *regs);
int wed_rs_ind_rx_ring_setup(struct mtk_wed_device *dev, void __iomem *regs);

void wed_rs_hw_lock(void);
void wed_rs_hw_unlock(void);
int wed_linux_claim(struct mtk_wed_device *d);
void wed_linux_unclaim(struct mtk_wed_device *d, int error);
struct mtk_wed_device *wed_linux_attached(int index);
void wed_linux_eth_dma(struct mtk_wed_device *d, bool active);
void wed_linux_warn(struct mtk_wed_device *d, const char *text);
int wed_linux_send(struct mtk_wed_device *d, u32 cmd, const void *data, int len, bool wait);
void wed_linux_write(struct mtk_wed_device *d, u32 reg, u32 value);
u32 wed_linux_read(struct mtk_wed_device *d, u32 reg);
void wed_linux_update(struct mtk_wed_device *d, u32 reg, u32 mask, u32 value);
u32 wed_linux_wdma_read(struct mtk_wed_device *d, u32 reg);
void wed_linux_wdma_write(struct mtk_wed_device *d, u32 reg, u32 value);
u32 wed_linux_wifi_read(struct mtk_wed_device *d, u32 reg);
void wed_linux_wifi_write(struct mtk_wed_device *d, u32 reg, u32 value);
void wed_linux_mirror_write(struct mtk_wed_device *d, u32 reg, u32 value);
bool wed_linux_poll(struct mtk_wed_device *d, u32 reg, u32 mask, u32 value, u32 delay, u32 timeout);
bool wed_linux_wdma_poll(struct mtk_wed_device *d, u32 reg, u32 mask, u32 value, u32 delay, u32 timeout);
void wed_linux_sleep_us(struct mtk_wed_device *d, u32 min, u32 max);
void wed_linux_set_flows(struct mtk_wed_device *d, u32 value);
void wed_linux_set_running(struct mtk_wed_device *d, bool value);
void wed_linux_set_init_done(struct mtk_wed_device *d, bool value);
void wed_linux_set_error(struct mtk_wed_device *d, int error);
void wed_linux_wo_deinit(struct mtk_wed_device *d);
void wed_linux_disable_offload(struct mtk_wed_device *d);
void wed_linux_revision(struct mtk_wed_device *d, u32 value);
void wed_linux_syscon(struct mtk_wed_device *d, bool active);
int wed_linux_fe_reset(struct mtk_wed_device *d, bool complete);
int wed_linux_prepare(struct mtk_wed_device *d);
#endif
