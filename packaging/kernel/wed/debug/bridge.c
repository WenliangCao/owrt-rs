// SPDX-License-Identifier: GPL-2.0-only
/* Linux debugfs, seq_file, register accessors and driver layout. */
#include <linux/seq_file.h>
#include "../../mtk_wed.h"
#include "../bridge.h"
#include "../wo/bridge.h"

/* Rust calls these while hw_lock pins the mt76 attachment. */
struct wed_debug_ring {
	u32 slots, stride;
};

struct wed_debug_capacity {
	u32 running, tx_token_start, tx_tokens, rx_init_tail, rx_packet_bytes;
	u32 wo_tx_mapped, wo_tx_peak;
	struct wed_debug_ring tx_bm, rx_bm, rro_bm, rro, tx[2], rx[2], wdma_tx[2], wdma_rx[2];
};

static_assert(sizeof(struct wed_debug_capacity) == 31 * sizeof(u32));
static_assert(MTK_WED_TX_QUEUES == 2 && MTK_WED_RX_QUEUES == 2);

void wed_debug_capacity(struct mtk_wed_device *d, struct wed_debug_capacity *out);
struct mtk_wed_device *wed_debug_device(struct mtk_wed_hw *hw);
u32 wed_debug_version(struct mtk_wed_hw *hw);
int wed_debug_read(struct mtk_wed_hw *hw, u32 reg, u32 *val);
void wed_debug_write(struct mtk_wed_hw *hw, u32 reg, u32 val);
u32 wed_debug_index(struct mtk_wed_hw *hw);
u32 wed_debug_wdma(struct mtk_wed_device *d, u32 reg);
u32 wed_debug_wpdma(struct mtk_wed_device *d, bool tx, u32 n, u32 reg);
void wed_debug_hex(struct seq_file *s, u32 pad, u32 value);
void wed_debug_dir(struct mtk_wed_hw *hw);

static struct wed_debug_ring wed_debug_ring(const struct mtk_wed_ring *r)
{
	return (struct wed_debug_ring){ READ_ONCE(r->size), READ_ONCE(r->desc_size) };
}

void wed_debug_capacity(struct mtk_wed_device *d, struct wed_debug_capacity *out)
{
	int i;

	out->running = READ_ONCE(d->running);
	out->tx_token_start = d->wlan.token_start;
	out->tx_tokens = d->wlan.nbuf;
	out->rx_init_tail = d->wlan.rx_npkt;
	out->rx_packet_bytes = d->wlan.rx_size;
	out->wo_tx_mapped = wed_wo_tx_count(d->hw);
	out->wo_tx_peak = wed_wo_tx_peak(d->hw);
	out->tx_bm.slots = READ_ONCE(d->tx_buf_ring.size);
	out->tx_bm.stride = d->hw->soc->tx_ring_desc_size;
	out->rx_bm.slots = READ_ONCE(d->rx_buf_ring.size);
	out->rx_bm.stride = sizeof(struct mtk_wed_bm_desc);
	out->rro_bm.slots = READ_ONCE(d->hw_rro.size);
	out->rro_bm.stride = sizeof(struct mtk_wed_bm_desc);
	out->rro = wed_debug_ring(&d->rro.ring);
	for (i = 0; i < 2; i++) {
		out->tx[i] = wed_debug_ring(&d->tx_ring[i]);
		out->rx[i] = wed_debug_ring(&d->rx_ring[i]);
		out->wdma_tx[i] = wed_debug_ring(&d->tx_wdma[i]);
		out->wdma_rx[i] = wed_debug_ring(&d->rx_wdma[i]);
	}
}

struct mtk_wed_device *wed_debug_device(struct mtk_wed_hw *hw)
{
	/* The Ethernet DMA switch temporarily releases hw_lock. Only expose a
	 * fully attached device in the slot originally pinned by this file.
	 */
	struct mtk_wed_device *d = wed_linux_attached(hw->index);

	return d && d->hw == hw ? d : NULL;
}

u32 wed_debug_version(struct mtk_wed_hw *hw)
{
	return hw->version;
}

int wed_debug_read(struct mtk_wed_hw *hw, u32 reg, u32 *val)
{
	return regmap_read(hw->regs, reg, val);
}

void wed_debug_write(struct mtk_wed_hw *hw, u32 reg, u32 val)
{
	regmap_write(hw->regs, reg, val);
}

u32 wed_debug_index(struct mtk_wed_hw *hw)
{
	return READ_ONCE(hw->debugfs_reg);
}

u32 wed_debug_wdma(struct mtk_wed_device *d, u32 reg)
{
	return wdma_r32(d, reg);
}

u32 wed_debug_wpdma(struct mtk_wed_device *d, bool tx, u32 n, u32 reg)
{
	void __iomem *base = tx ? READ_ONCE(d->tx_ring[n].wpdma) :
				  READ_ONCE(d->rx_ring[n].wpdma);

	return base ? readl(base + reg) : 0;
}

void wed_debug_hex(struct seq_file *s, u32 pad, u32 value)
{
	seq_printf(s, "%*s %08x\n", (int)pad, "", value);
}

static int wed_debug_idx_get(void *data, u64 *val)
{
	*val = wed_debug_index(data);
	return 0;
}

static int wed_debug_idx_set(void *data, u64 val)
{
	struct mtk_wed_hw *hw = data;

	WRITE_ONCE(hw->debugfs_reg, (u32)val);
	return 0;
}

int wed_debug_reg_get(void *data, u64 *value);
int wed_debug_reg_set(void *data, u64 value);
DEFINE_DEBUGFS_ATTRIBUTE(wed_idx, wed_debug_idx_get, wed_debug_idx_set, "%llu\n");
DEFINE_DEBUGFS_ATTRIBUTE(wed_val, wed_debug_reg_get, wed_debug_reg_set, "0x%08llx\n");

void wed_debug_dir(struct mtk_wed_hw *hw)
{
	snprintf(hw->dirname, sizeof(hw->dirname), "wed%d", hw->index);
	hw->debugfs_dir = debugfs_create_dir(hw->dirname, NULL);
	/* DEFINE_DEBUGFS_ATTRIBUTE provides debugfs_file_get/put on each access. */
	debugfs_create_file_unsafe("regidx", 0600, hw->debugfs_dir, hw, &wed_idx);
	debugfs_create_file_unsafe("regval", 0600, hw->debugfs_dir, hw, &wed_val);
}

/* seq_read and seq_lseek need the full debugfs proxy during hw removal. */
#define WED_SEQ(name) \
	int wed_debug_##name(struct seq_file *s, struct mtk_wed_hw *hw); \
	static int wed_##name##_show(struct seq_file *s, void *unused) \
	{ \
		return wed_debug_##name(s, s->private); \
	} \
	DEFINE_SHOW_ATTRIBUTE(wed_##name); \
	void wed_debug_add_##name(struct mtk_wed_hw *hw); \
	void wed_debug_add_##name(struct mtk_wed_hw *hw) \
	{ \
		debugfs_create_file(#name, 0400, hw->debugfs_dir, hw, &wed_##name##_fops); \
	}

WED_SEQ(txinfo)
WED_SEQ(rxinfo)
WED_SEQ(amsdu)
WED_SEQ(rtqm)
WED_SEQ(rro)
WED_SEQ(memory)
