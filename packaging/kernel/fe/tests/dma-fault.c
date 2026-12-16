// SPDX-License-Identifier: GPL-2.0-only
// Test-only device seam. Model resource ownership, not actual MMIO.
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef uint32_t u32;
typedef uint64_t u64;
#define OWRT_FE_DMA_TYPES_ONLY
#include "../dma.h"

enum { LRO_CTRL = 0xfe10, LRO_EN = 1, LRO_REQ = 2, LRO_BUSY = 4 };

static struct {
	int fail_at, acquisition, maps, unmaps, owned_chunks;
	int RX[2][4], rx_maps, rx_unmaps, frags, frees;
	int rings, stops, enables, p_qchecks;
	bool tx, frc, mode_pool, rx_pool[2], rx_table[2], wait_busy, busy, lro, addr36, sram, lro_flush_busy;
	u32 lro_ctrl, lro_requests;
} f;

static bool acquire(void) { return ++f.acquisition != f.fail_at; }
static unsigned num(bool qdma) { return qdma ? 1 : 0; }

void fe_os_dma_config(void *eth, struct fe_dma_config *c)
{
	*c = (struct fe_dma_config){
		.qdma = 1, .page_pool = f.mode_pool, .hwlro = f.lro, .sram = f.sram, .fq_count = 5, .fq_chunk = 2,
		.fq_page = 2048, .tx_count = 4, .rx_count = 4, .rx_rings = 4,
		.tx_queues = 16, .tx_stride = 32, .rx_stride = 16,
		.q_glo = 0xff00, .p_glo = 0xff04, .q_set = 1, .p_qset = 1,
	};
}

u32 mtk_r32(void *eth, u32 reg) { return reg == LRO_CTRL ? f.lro_ctrl : 0; }
void mtk_w32(void *eth, u32 val, u32 reg)
{
	if (reg == LRO_CTRL) {
		f.lro_ctrl = val;
		if (val == 0 && f.lro_flush_busy) {
			f.busy = true;
			f.lro_flush_busy = false;
		}
		if (val == LRO_REQ) {
			f.lro_ctrl |= LRO_BUSY;
			f.lro_requests++;
		}
	}
	if (reg >= 0xff00) {
		assert(f.frags == 8);
		f.enables++;
	}
}

int fe_os_dma_wait_init(void *eth, u32 reg)
{
	++f.p_qchecks;
	return (reg == 0xff04 && f.wait_busy) ? -16 : 0;
}
void fe_os_dma_disable(void *eth, u32 reg) { ++f.stops; }
bool fe_os_dma_busy(void *eth, u32 reg) { return f.busy; }
void fe_os_dma_sleep(void) {}
void fe_os_dma_publish(void) {}
bool fe_os_dma_fq_ring(void *eth, bool sram, u32 bytes, u64 *phys)
{
	assert(sram == f.sram && bytes == 5 * 32);
	*phys = sram ? 0x90000000 : 0;
	return f.frc = acquire();
}
void fe_os_dma_fq_destroy(void *eth, bool sram, u32 bytes) { f.frc = false; }
bool fe_os_dma_fq_map(void *eth, u32 chunk, u32 bytes, u64 *out)
{
	assert(f.frc && bytes == (chunk == 2 ? 2048 : 4096));
	if (!acquire()) return false;
	*out = (f.addr36 ? UINT64_C(0xa00000000) : 0) + 4096 * chunk; /* Zero is an ordinary valid DMA address. */
	++f.maps;
	f.owned_chunks |= 1 << chunk;
	return true;
}
void fe_os_dma_fq_unmap(void *eth, u32 chunk, u32 bytes)
{
	assert(bytes == (chunk == 2 ? 2048 : 4096));
	if (f.owned_chunks & (1 << chunk)) {
		f.owned_chunks &= ~(1 << chunk);
		++f.unmaps;
	}
}
void fe_os_dma_fq_slot(void *eth, u32 offset, u64 addr, u32 next)
{
	if (f.addr36) {
		assert(addr >> 32 == 0xa);
		addr &= UINT32_MAX;
	}
	assert(offset == 32 * (addr / 2048));
	assert(next == (f.sram ? 0x90000000 : 0) + offset + 32);
}
bool fe_os_dma_tx_alloc(void *eth, bool sram, u32 count, u32 bytes, u32 offset, u64 *phys)
{
	assert(sram == f.sram && offset == 5 * 32 && bytes == 4 * 32);
	*phys = sram ? 0x90000000 + offset : 0;
	return f.tx = acquire();
}
bool fe_os_dma_pdma_tx_alloc(void *eth, u32 bytes, u64 *phys) { assert(false); return false; }
void fe_os_dma_tx_slot(void *eth, u32 offset, u32 next) { assert(f.tx); }
void fe_os_dma_pdma_tx_slot(void *eth, u32 idx) { assert(false); }
void fe_os_dma_tx_finalize(void *eth, u32 offset) { assert(f.tx); }
u32 fe_os_dma_tx_slots(void *eth) { return f.tx ? 4 : 0; }
u32 fe_os_dma_rx_slots(void *ring) { return f.rx_table[ring == &f.rx_pool[1]] ? 4 : 0; }
void fe_os_dma_tx_release_slot(void *eth, u32 idx) { assert(f.tx && idx < 4); }
void fe_os_dma_tx_destroy(void *eth, bool sram, u32 bytes) { f.tx = false; }
void *fe_os_dma_netdev(void *eth, u32 idx) { return NULL; }
void fe_os_dma_reset_queue(void *dev, u32 queue) { assert(false); }
int fe_os_dma_rx_alloc_table(void *eth, u32 ring, bool qdma, bool lro, u32 count)
{
	return (f.rx_table[num(qdma)] = acquire()) ? 0 : -12;
}
int fe_os_dma_rx_pool_create(void *eth, u32 ring, bool qdma, u32 count)
{
	assert(f.mode_pool && f.rx_table[num(qdma)]);
	return (f.rx_pool[num(qdma)] = acquire()) ? 0 : -12;
}
int fe_os_dma_rxq_register(void *eth, u32 ring, bool qdma)
{
	assert(f.rx_pool[num(qdma)]);
	return acquire() ? 0 : -12;
}
int fe_os_dma_rxq_set_pool(void *eth, u32 ring, bool qdma)
{
	assert(f.rx_pool[num(qdma)]);
	return acquire() ? 0 : -12;
}
bool fe_os_dma_rx_alloc_desc(void *eth, u32 ring, bool qdma, u32 bytes, bool sram, u32 ofs, u64 *phys)
{
	assert(f.rx_table[num(qdma)]);
	assert(sram == (f.sram && !qdma));
	assert(bytes == 4 * 16 && ofs == 4 * 32);
	*phys = sram ? 0x90000000 + 5 * 32 + ofs : 0;
	if (!acquire()) return false;
	f.rings |= 1 << num(qdma);
	return true;
}
void *fe_os_dma_rx_alloc_frag(void *eth, u32 ring, bool qdma)
{
	assert(f.rings & (1 << num(qdma)));
	if (!acquire()) return NULL;
	f.frags++;
	return &f;
}
void *fe_os_dma_rx_pool_slot(void *eth, u32 ring, bool qdma, u64 *phys)
{
	assert(f.rx_pool[num(qdma)]);
	*phys = f.addr36 ? UINT64_C(0x700000000) : 0;
	return fe_os_dma_rx_alloc_frag(eth, ring, qdma);
}
bool fe_os_dma_rx_needs_large_frag(void *eth, u32 ring, bool qdma) { return false; }
bool fe_os_dma_rx_map(void *eth, u32 ring, bool qdma, void *p, u64 *phys)
{
	assert(!f.mode_pool && p == &f);
	*phys = f.addr36 ? UINT64_C(0x700000000) : 0;
	if (!acquire()) return false;
	++f.rx_maps;
	return true;
}
void fe_os_dma_rx_slot(void *eth, u32 ring, bool qdma, u32 idx, u64 phys, void *p)
{
	assert(phys == (f.addr36 ? UINT64_C(0x700000000) : 0) && p == &f && f.RX[num(qdma)][idx] == 0);
	f.RX[num(qdma)][idx] = 1;
}
void fe_os_dma_rx_finalize(void *eth, u32 ring, bool qdma, u32 ptr) {}
void *fe_os_dma_rx_take_slot(void *eth, u32 ring, bool qdma, u32 idx)
{
	int old = f.RX[num(qdma)][idx];
	f.RX[num(qdma)][idx] = 0;
	return old ? &f : NULL;
}
void fe_os_dma_rx_unmap(void *eth, u32 ring, bool qdma, u32 idx)
{
	assert(!f.mode_pool);
	++f.rx_unmaps;
}
void *fe_os_dma_rx_ring(void *eth, u32 ring, bool qdma) { return &f.rx_pool[num(qdma)]; }
void fe_os_dma_rx_destroy(void *eth, u32 ring, bool qdma, bool sram, u32 bytes)
{
	for (int i = 0; i < 4; i++) assert(!f.RX[num(qdma)][i]);
	f.rings &= ~(1 << num(qdma));
	f.rx_pool[num(qdma)] = f.rx_table[num(qdma)] = false;
}
void *fe_os_dma_pool(void *ring) { return *(bool *)ring ? &f : NULL; }
void fe_os_dma_frag_put(void *data) { assert(data == &f); ++f.frees; }
void fe_os_dma_pool_put(void *pool, void *data, bool napi) { assert(f.mode_pool); fe_os_dma_frag_put(data); }
void *fe_os_dma_alloc_lro_process(void) { assert(false); return NULL; }
void fe_os_dma_lro_config(struct fe_lro_config *c)
{
	*c = (struct fe_lro_config){
		.ctrl0 = LRO_CTRL, .enabled = LRO_EN, .relinquish = LRO_REQ, .busy = LRO_BUSY,
	};
}
bool fe_os_dma_has_pool(void *eth) { return f.mode_pool; }
void *fe_os_dma_lro_frag(u32 gfp) { assert(false); return NULL; }
void *fe_os_dma_pool_get(void *pp, u64 *dma_addr, u32 gfp) { assert(false); return NULL; }

extern int mtk_start_dma(void *eth);
extern bool mtk_stop_dma(void *eth, u32 reg);
extern void mtk_dma_free(void *eth);

static void released(void)
{
	assert(f.maps == f.unmaps && f.owned_chunks == 0);
	assert(f.rx_maps == f.rx_unmaps && f.frags == f.frees);
	assert(!f.frc && !f.tx && f.rings == 0);
	assert(!f.rx_table[0] && !f.rx_table[1] && !f.rx_pool[0] && !f.rx_pool[1]);
}

int main(void)
{
	unsigned points = 0;
	for (unsigned pool = 0; pool <= 1; pool++) {
		memset(&f, 0, sizeof(f));
		f.mode_pool = pool;
		f.wait_busy = true;
		assert(mtk_start_dma(&f) == -16 && f.p_qchecks == 2);
		assert(f.acquisition == 0);
		released();
		f.wait_busy = false;
		assert(mtk_start_dma(&f) == 0 && f.enables == 2);
		f.busy = true;
		assert(!mtk_stop_dma(&f, 0xff00));
		assert(f.maps == 3 && !f.unmaps && !f.frees);
		f.busy = false;
		assert(mtk_stop_dma(&f, 0xff00) && mtk_stop_dma(&f, 0xff04));
		mtk_dma_free(&f);
		released();
		const int count = f.acquisition;
		for (int i = 1; i <= count; i++) {
			memset(&f, 0, sizeof(f));
			f.mode_pool = pool;
			f.fail_at = i;
			assert(mtk_start_dma(&f) == -12 && f.enables == 0);
			released();
			points++;
		}
	}
	/* Nonzero high nibbles on streaming addresses and a 32-bit on-chip
	 * SRAM window for the coherent FQ -> TX -> PDMA rings are independent.
	 */
	memset(&f, 0, sizeof(f));
	f.mode_pool = f.addr36 = f.sram = true;
	assert(mtk_start_dma(&f) == 0);
	assert(mtk_stop_dma(&f, 0xff00) && mtk_stop_dma(&f, 0xff04));
	mtk_dma_free(&f);
	released();

	/* Issuing a second relinquish request could restart the hardware
	 * operation; recovering after a reset must not request it again.
	 */
	memset(&f, 0, sizeof(f));
	f.lro = true;
	f.lro_ctrl = LRO_EN;
	assert(!mtk_stop_dma(&f, 0xff04));
	assert(!mtk_stop_dma(&f, 0xff04));
	assert(f.lro_requests == 1);
	f.lro_ctrl = LRO_REQ;
	f.lro_flush_busy = true;
	assert(!mtk_stop_dma(&f, 0xff04)); /* Aggregation flush made PDMA busy. */
	assert(f.lro_ctrl == 0 && f.lro_requests == 1);
	f.busy = false;
	assert(mtk_stop_dma(&f, 0xff04));
	assert(f.lro_requests == 1);
	printf("%u DMA allocation/registration/map failure points plus SRAM/36-bit and LRO retained retry passed\n", points);
	return 0;
}
