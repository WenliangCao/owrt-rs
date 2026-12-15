/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef MTK_WED_RS_WO_H
#define MTK_WED_RS_WO_H

struct wo_linux;
struct mtk_wed_hw;
struct mtk_wed_wo;
struct mtk_wed_device;
struct firmware;
struct wo_region {
	u32 start, size;
};

/* The struct mtk_wed_wo handle is opaque. Only Rust dereferences it. */
bool mtk_wed_wo_stop_cpu(struct mtk_wed_wo *wo);
void wed_wo_irq(struct mtk_wed_wo *wo);
void wed_wo_tasklet(struct mtk_wed_wo *wo);

/* hw_lock pins the attachment. Read count before peak. Zero means no WO. */
u32 wed_wo_tx_count(struct mtk_wed_hw *hw);
u32 wed_wo_tx_peak(struct mtk_wed_hw *hw);

void *wed_wo_zalloc(size_t size);
void wed_wo_free(void *ptr);
struct wo_linux *wed_wo_context(struct mtk_wed_hw *hw, struct mtk_wed_wo *wo);
void wed_wo_publish(struct mtk_wed_hw *hw, struct mtk_wed_wo *wo);
struct mtk_wed_wo *wed_wo_current(struct mtk_wed_hw *hw);
bool wed_wo_rx_capable(struct mtk_wed_device *dev);
struct mtk_wed_wo *wed_wo_get(struct mtk_wed_device *dev);
int wed_wo_regs(struct wo_linux *c);
int wed_wo_irq_request(struct wo_linux *c);
void wed_wo_irq_release(struct wo_linux *c);
void wed_wo_schedule(struct wo_linux *c);
int wed_wo_read(struct wo_linux *c, bool boot, u32 reg, u32 *val);
int wed_wo_write(struct wo_linux *c, bool boot, u32 reg, u32 val);
void wed_wo_wmb(void);
void wed_wo_rmb(void);
void *wed_wo_coherent(struct wo_linux *c, u64 *addr);
void wed_wo_free_coherent(struct wo_linux *c, void *ptr, u64 addr);
int wed_wo_fragment(struct wo_linux *c, bool rx, u8 **ptr, u64 *addr);
void wed_wo_unmap(struct wo_linux *c, bool rx, u64 addr);
void wed_wo_free_fragment(void *ptr);
bool wed_wo_same_page(const u8 *a, const u8 *b);
void wed_wo_drain(struct wo_linux *c, const u8 *retained);
void wed_wo_sync(struct wo_linux *c, bool rx, u64 addr, bool cpu);
void wed_wo_tx_lock(struct wo_linux *c);
void wed_wo_tx_unlock(struct wo_linux *c);
void wed_wo_reply_lock(struct wo_linux *c);
void wed_wo_reply_unlock(struct wo_linux *c);
void wed_wo_reinit(struct wo_linux *c);
void wed_wo_complete(struct wo_linux *c);
bool wed_wo_wait(struct wo_linux *c, u32 seconds);
void wed_wo_timeout(struct wo_linux *c, int cmd, u16 seq);
void wed_wo_stats(struct wo_linux *c, const u8 *bytes);
void wed_wo_log(struct wo_linux *c, const u8 *bytes, int len);
void wed_wo_profile(struct wo_linux *c, u32 sn, u32 total, u32 rro, u32 mod);
void wed_wo_target(struct wo_linux *c, u32 *version, u32 *index, bool *mt7981);
int wed_wo_region(struct wo_linux *c, const char *name, bool reserved,
		  struct wo_region *out);
int wed_wo_download(u32 start, const u8 *src, size_t len);
int wed_wo_request(struct wo_linux *c, const char *name,
		   const struct firmware **fw, const u8 **bytes, size_t *len);
void wed_wo_release(const struct firmware *fw);
void wed_wo_fw_log(struct wo_linux *c, const u8 *trailer);
int wed_wo_scratch(struct wo_linux *c, u32 value);
int wed_wo_wait_scratch(struct wo_linux *c, u32 interval, u32 timeout);
#endif
