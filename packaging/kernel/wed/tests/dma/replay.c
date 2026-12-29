// SPDX-License-Identifier: GPL-2.0-only
/* No DMA hardware. Compare the extracted Linux driver with the production
 * Rust object and C bridge behind the same allocator, mt76 and MMIO trace. */
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef uint64_t u64, dma_addr_t, phys_addr_t;
typedef uint32_t u32, __le32;
typedef uint16_t u16, __le16;
typedef uint8_t u8;
#define __packed __attribute__((packed))
#define __aligned(n) __attribute__((aligned(n)))
#define __iomem
#define BIT(n) (1U << (n))
#define GENMASK(h, l) ((UINT32_MAX >> (31 - (h))) & (UINT32_MAX << (l)))
#define FIELD_PREP(m, x) ((((u32)(x)) << __builtin_ctz(m)) & (m))
#define READ_ONCE(x) (x)
#define WRITE_ONCE(x, v) ((x) = (v))
#define ARRAY_SIZE(a) (sizeof(a) / sizeof((a)[0]))
#define WARN_ON(x) (x)
#define TX_DMA_PREP_ADDR64(a) ((a) >> 32)
#define RX_DMA_PREP_ADDR64(a) ((a) >> 32)
#define cpu_to_le32(a) (a)
#define CONFIG_NET_MEDIATEK_SOC_WED 1
#define PAGE_SHIFT 12
#define PAGE_SIZE (1U << PAGE_SHIFT)
#define GFP_KERNEL 0
#define GFP_DMA32 0
#define __GFP_NOWARN 0
#define __GFP_ZERO 0
#define __GFP_COMP 0
#define DMA_BIDIRECTIONAL 0
#define DMA_TO_DEVICE 1
#define get_order(n) (__builtin_ctz(n) - PAGE_SHIFT)
#include "mtk_wed_regs.h"
#include "types.inc"
#include "bridge.h"
#include "fixture.h"

/* Guard each allocation, including pages touched only from uninstrumented
 * Rust. A successful transition changes both resource counts and live bytes. */
struct list_head { struct list_head *next, *prev; };
struct page { struct list_head lru; unsigned long private; };
struct block { size_t bytes; u64 bus; u32 state; u32 pad; struct page page; };
#define list_entry(ptr, type, member) ((type *)((char *)(ptr) - offsetof(type,member)))
#define page_private(p) ((p)->private)
#define set_page_private(p,v) ((p)->private = (v))
struct trace { u32 bank, reg, value; };
struct fixture {
	struct mtk_wed_device d;
	struct mtk_wed_hw hw;
	u32 window[4];
	struct trace trace[256];
	u32 ntrace, cpu_sync, device_sync, maps, next, attempts, fail_at;
	u32 ntokens, releases, count, head, tx_calls, pins, bank;
	size_t bytes, peak, table;
	u64 dlm, len;
	bool legacy, bad_map, bad_coherent;
};
static struct fixture *f;
static u64 compared;
static unsigned int cases, injected, mmio;
static const u64 canary = 0xbacd1324cafe1234ULL;

u32 fixture_version(struct mtk_wed_device *d) { return d->version; }
bool fixture_hw_rro(struct mtk_wed_device *d) { return d->wlan.hw_rro; }
u32 fixture_nrx(void) { return f->count; }

static bool fail(void) { return ++f->attempts == f->fail_at; }

static void *acquire(size_t n)
{
	if (fail()) return NULL;
	struct block *b = calloc(1, sizeof(*b) + n + sizeof(canary));
	assert(b && n > 0);
	b->bytes = n;
	memcpy((char *)(b + 1) + n, &canary, sizeof(canary));
	f->bytes += n;
	if (f->bytes > f->peak) f->peak = f->bytes;
	return b + 1;
}

static struct block *block(void *p) { return (struct block *)p - 1; }
static void release(void *p)
{
	if (!p) return;
	struct block *b = block(p);
	assert(!b->state && f->bytes >= b->bytes);
	assert(!memcmp((char *)p + b->bytes, &canary, sizeof(canary)));
	f->bytes -= b->bytes;
	free(b);
}

static void *table(u32 n, u32 size)
{
	f->table = n * size;
	return acquire(f->table);
}
#define kcalloc(n, sz, flags) table(n, sz)
#define devm_kcalloc(dev, n, sz, flags) table(n, sz)
#define kfree(p) release(p)
#define __get_free_pages(flags, order) ((unsigned long)acquire(PAGE_SIZE << (order)))
static struct page *get_page(void)
{
	void *p = acquire(PAGE_SIZE);
	if (!p) return NULL;
	struct page *page = &block(p)->page;
	page->lru.next = (void *)2; /* reserve low bits for page flags */
	return page;
}
#define page_to_virt(p) ((void *)(list_entry(p,struct block,page) + 1))
#define __dev_alloc_page(flags) get_page()
#define alloc_page(flags) get_page()
static void __free_page(struct page *page)
{
	assert(page->lru.next == (void *)2 && !page->lru.prev && !page_private(page));
	release(page_to_virt(page));
}
static void free_pages(unsigned long addr, int order)
{
	assert(block((void *)addr)->bytes == (PAGE_SIZE << order));
	release((void *)addr);
}

static u64 next_bus(size_t n)
{
	u64 bus = f->next;
	f->next += n + PAGE_SIZE; /* discontiguous DMA address space */
	return bus;
}
static void *dma_alloc_coherent(struct device *dev, size_t n, dma_addr_t *bus, int flags)
{
	void *ptr = acquire(n);
	if (!ptr) return NULL;
	*bus = block(ptr)->bus = f->bad_coherent ? UINT32_MAX : next_bus(n);
	return ptr;
}
static void dma_free_coherent(struct device *dev, size_t n, void *p, dma_addr_t bus)
{
	assert(p && n == block(p)->bytes && block(p)->bus == bus);
	release(p);
}

/* The association map verifies matching device/length/direction and ownership. */
static struct block *mapped[2][65536];
static struct block **owner(u64 bus) { return &mapped[f->bank][(bus >> PAGE_SHIFT) & 65535]; }
static dma_addr_t dma_map_single(struct device *dev, void *p, size_t n, int dir)
{
	if (fail()) return UINT64_MAX;
	struct block *b = block(p);
	assert(b->bytes == n && !b->state);
	b->bus = f->bad_map ? UINT32_MAX : next_bus(n);
	assert(!*owner(b->bus));
	*owner(b->bus) = b;
	b->state = dir + 1;
	f->maps++;
	return b->bus;
}
#define dma_map_page(d, p, off, n, dir) dma_map_single(d, page_to_virt(p), n, dir)
#define dma_mapping_error(d, bus) ((bus) == UINT64_MAX)
static void dma_unmap_single(struct device *dev, u64 bus, size_t n, u32 dir)
{
	struct block *b = *owner(bus);
	assert(b && b->bytes == n && b->bus == bus);
	assert(b->state == dir + 1 || (b->state == 3 && dir == DMA_BIDIRECTIONAL));
	*owner(bus) = NULL;
	b->state = 0;
	assert(f->maps--);
}
#define dma_unmap_page(d, bus, n, dir) dma_unmap_single(d, bus, n, dir)
static void dma_sync_single_for_cpu(struct device *dev, u64 bus, size_t n, u32 dir)
{
	struct block *b = *owner(bus);
	assert(b && b->state == 1 && b->bytes == n && !dir);
	b->state = 3;
	f->cpu_sync++;
}
static void dma_sync_single_for_device(struct device *dev, u64 bus, size_t n, u32 dir)
{
	struct block *b = *owner(bus);
	assert(b && b->state == 3 && b->bytes == n && !dir);
	b->state = 1;
	f->device_sync++;
}

struct resource { u64 start, size; };
struct reserved_mem { u64 base, size; };
static struct device_node *of_parse_phandle(struct device_node *np, const char *name, int index)
{
	if (f->legacy && !strcmp(name, "mediatek,wo-dlm")) return NULL;
	f->pins++;
	return (struct device_node *)f;
}
static int of_address_to_resource(struct device_node *np, int i, struct resource *out)
{
	*out = (struct resource) {f->dlm, f->len};
	return 0;
}
static void of_node_put(struct device_node *np) { assert(f->pins--); }
#define of_property_match_string(node, name, key) 0
#define resource_size(r) ((r)->size)
static struct reserved_mem *of_reserved_mem_lookup(struct device_node *np)
{
	static struct reserved_mem rmem;
	rmem = (struct reserved_mem) {f->dlm, f->len};
	return &rmem;
}

void record(u32 bank, u32 reg, u32 value)
{
	assert(f->ntrace < ARRAY_SIZE(f->trace));
	f->trace[f->ntrace++] = (struct trace) {bank, reg, value};
}
static u32 readl(void *p)
{
	u32 reg = (char *)p - (char *)f->window;
	assert(reg <= 8 && !(reg % 4));
	record(5, reg, *(u32 *)p);
	return *(u32 *)p;
}
static void writel(u32 v, void *p)
{
	u32 reg = (char *)p - (char *)f->window;
	assert(reg <= 8 && !(reg % 4));
	record(4, reg, v);
	*(u32 *)p = v;
}
#define wed_w32(dev, r, v) record(0,r,v)
#define wdma_w32(dev, r, v) record(1,r,v)
#define wed_set(dev, r, v) record(2,r,v)
#define wed_clr(dev, r, v) record(3,r,v)
#define wpdma_tx_w32(dev, i, r, v) writel(v, (dev)->tx_ring[i].wpdma + (r))
#define wpdma_rx_w32(dev, i, r, v) writel(v, (dev)->rx_ring[i].wpdma + (r))
#include "bridge.inc"
#include "reference.inc"

/* Use a nontrivial callback to prove the driver's physical address, offsets,
 * initialized bytes and token progression. The chip callback stays in mt76. */
static u32 init_tx(void *p, dma_addr_t bus, int token)
{
	struct block *b = *owner(bus);
	assert(b && b->state == 3 && bus >= b->bus && bus + 2048 <= b->bus + b->bytes);
	assert((char *)p == (char *)(b + 1) + (bus - b->bus));
	assert(token == f->d.wlan.token_start + f->tx_calls++);
	memcpy(p, &token, sizeof(token));
	return f->head;
}

static void release_rx(struct mtk_wed_device *d)
{
	assert(d == &f->d && d->rx_buf_ring.desc && f->ntokens);
	f->releases++;
	f->ntokens = 0;
}
static u32 init_rx(struct mtk_wed_device *d, int count)
{
	assert(!f->ntokens && count == d->wlan.rx_npkt && count <= d->rx_buf_ring.size);
	if (fail()) {
		f->ntokens = count / 2;
		release_rx(d); /* mt76's callback unwinds its own partial fill */
		return -ENOMEM;
	}
	for (int i = 0; i < count; i++) {
		d->rx_buf_ring.desc[i].buf0 = i * 2048;
		d->rx_buf_ring.desc[i].token = (u32)i << 16;
	}
	f->ntokens = count;
	return 0;
}

static void init(struct fixture *x, u32 version)
{
	f = x;
	memset(f, 0, sizeof(*f));
	f->dlm = 0x151e8000;
	f->len = 8192;
	f->head = 76;
	f->count = MTK_WED_RX_RING_SIZE;
	f->window[0] = 0x76541000;
	f->window[1] = 2048;
	f->window[2] = 1023;
	f->hw.soc = version == 1 ? &mt7622_data : (version == 2 ? &mt7986_data : &mt7988_data);
	f->d.hw = &f->hw;
	f->d.version = f->hw.version = version;
	f->d.wlan.nbuf = f->d.wlan.token_start = version == 3 ? 8192 : 4096;
	f->d.wlan.rx_npkt = version == 3 ? 24576 : 12288;
	f->d.wlan.rx_nbuf = 65536;
	f->d.wlan.rx_size = 1664;
	f->d.wlan.hw_rro = version == 3;
	f->d.wlan.init_buf = init_tx;
	f->d.wlan.init_rx_buf = init_rx;
	f->d.wlan.release_rx_buf = release_rx;
}

static int run(enum task op, u32 i, bool reset)
{
	return exercise(&f->d, op, i, f->window, reset);
}
static int reference(enum task op, int i, bool reset)
{
	struct mtk_wed_device *d = &f->d;
	switch (op) {
	case TX_POOL: return mtk_wed_tx_buffer_alloc(d);
	case AMSDU_POOL: return mtk_wed_amsdu_buffer_alloc(d);
	case RRO_RING: return mtk_wed_rro_alloc(d);
	case RX_POOL: return mtk_wed_rx_buffer_alloc(d);
	case IDLE:
		for (int n = 0; n < 2; n++)
			if (!d->rx_wdma[n].desc)
				assert(!mtk_wed_wdma_rx_ring_setup(d, n, 16, false));
#ifdef MTK_WDMA_GLO_CFG_RESV_BUFF
		if (mtk_wed_is_v2(d->hw) && !d->rx_ring[0].desc)
			return mtk_wed_wdma_tx_ring_setup(d, 0, MTK_WED_WDMA_RING_SIZE, !!d->tx_wdma[0].desc);
#endif
		return 0;
	case TX_SETUP: return mtk_wed_tx_ring_setup(d, i, f->window, reset);
	case RX_SETUP: return mtk_wed_rx_ring_setup(d, i, f->window, reset);
	case FREE_SETUP: return mtk_wed_txfree_ring_setup(d, f->window);
	case RESET:
		for (int n = 0; n < 2; n++) {
			if (d->tx_ring[n].desc)
				mtk_wed_ring_reset(&d->tx_ring[n], MTK_WED_TX_RING_SIZE, true);
			if (d->rx_ring[n].desc)
				mtk_wed_ring_reset(&d->rx_ring[n], MTK_WED_RX_RING_SIZE, false);
		}
		return 0;
	default: abort();
	}
}

static void match(void *a, void *b, size_t bytes)
{
	assert(a && b && !memcmp(a, b, bytes));
	compared += bytes;
}
static void compare_ring(struct mtk_wed_ring *a, struct mtk_wed_ring *b)
{
	assert(a->reg_base == b->reg_base && !!a->wpdma == !!b->wpdma);
	assert(a->flags == b->flags && a->desc_phys == b->desc_phys);
	assert(a->size == b->size && a->desc_size == b->desc_size);
	assert(!!a->desc == !!b->desc);
	if (a->desc) match(a->desc, b->desc, a->size * a->desc_size);
}
static void compare(struct fixture *a, struct fixture *b, enum task op, u32 i, bool reset)
{
	f = a;
	assert(!reference(op, i, reset));
	f = b;
	assert(!run(op, i, reset));
	assert(a->ntrace == b->ntrace && !memcmp(a->trace,b->trace,a->ntrace * sizeof(*a->trace)));
	mmio += a->ntrace;
	a->ntrace = b->ntrace = 0;
	assert(!memcmp(a->window,b->window,sizeof(a->window)));
	assert(a->cpu_sync == b->cpu_sync && a->device_sync == b->device_sync);
	assert(a->maps == b->maps && a->ntokens == b->ntokens);
	assert(a->tx_calls == b->tx_calls && !a->pins && !b->pins);
	assert(a->next == b->next);
	struct mtk_wed_device *x = &a->d, *y = &b->d;
	if (op == TX_POOL) {
		assert(x->tx_buf_ring.size == y->tx_buf_ring.size);
		assert(x->tx_buf_ring.desc_phys == y->tx_buf_ring.desc_phys);
		match(x->tx_buf_ring.desc, y->tx_buf_ring.desc,
		      x->tx_buf_ring.size * x->hw->soc->tx_ring_desc_size);
		struct page *p = y->tx_buf_ring.first;
		for (int j = a->maps - 1; j >= 0; j--) {
			assert(p && x->tx_buf_ring.pages[j].phy_addr == page_private(p));
			match(page_to_virt(x->tx_buf_ring.pages[j].p), page_to_virt(p), PAGE_SIZE);
			p = p->lru.prev ? list_entry(p->lru.prev,struct page,lru) : NULL;
		}
		assert(!p);
	} else if (op == RX_POOL) {
		assert(x->rx_buf_ring.size == y->rx_buf_ring.size);
		assert(x->rx_buf_ring.desc_phys == y->rx_buf_ring.desc_phys);
		match(x->rx_buf_ring.desc,y->rx_buf_ring.desc, x->rx_buf_ring.size * 8);
		if (x->wlan.hw_rro) {
			assert(x->hw_rro.size == y->hw_rro.size);
			assert(x->hw_rro.desc_phys == y->hw_rro.desc_phys);
			match(x->hw_rro.desc,y->hw_rro.desc,x->hw_rro.size * 8);
			struct page *p = y->hw_rro.first;
			for (int j = MTK_WED_RX_PG_BM_CNT / MTK_WED_RX_BUF_PER_PAGE - 1; j >= 0; j--) {
				assert(p && x->hw_rro.pages[j].phy_addr == page_private(p));
				p = p->lru.prev ? list_entry(p->lru.prev,struct page,lru) : NULL;
			}
			assert(!p);
		}
	} else if (op == AMSDU_POOL && a->hw.wed_amsdu) {
		for (int j = 0; j < MTK_WED_AMSDU_NPAGES; j++) {
			assert(a->hw.wed_amsdu[j].txd_phy == b->hw.wed_amsdu[j].txd_phy);
			match(a->hw.wed_amsdu[j].txd,b->hw.wed_amsdu[j].txd,MTK_WED_AMSDU_BUF_SIZE);
		}
	} else if (op == RRO_RING) {
		assert(x->rro.miod_phys == y->rro.miod_phys && x->rro.fdbk_phys == y->rro.fdbk_phys);
		compare_ring(&x->rro.ring, &y->rro.ring);
	}
	for (int j = 0; j < 2; j++) {
		compare_ring(&x->tx_ring[j], &y->tx_ring[j]);
		compare_ring(&x->rx_ring[j], &y->rx_ring[j]);
		compare_ring(&x->rx_wdma[j], &y->rx_wdma[j]);
		compare_ring(&x->tx_wdma[j], &y->tx_wdma[j]);
	}
	compare_ring(&x->txfree_ring,&y->txfree_ring);
	cases++;
}

static void differential(u32 version, bool idle)
{
	struct fixture a, b;
	init(&a, version);
	init(&b, version);
	b.bank = 1;
	a.legacy = b.legacy = idle;
	compare(&a,&b,TX_POOL,0,false);
	assert(a.table == a.bytes - b.bytes && !b.table);
	if (!idle) printf("v%u TX page table %zu -> %zu bytes\n",version,a.table,b.table);
	compare(&a,&b,AMSDU_POOL,0,false);
	if (version != 1) compare(&a,&b,RRO_RING,0,false);
	const int n = idle ? 1 : 2;
	for (int i = 0; i < n; i++) {
		compare(&a,&b,TX_SETUP,i,false);
		if (version != 1) compare(&a,&b,RX_SETUP,i,false);
	}
	compare(&a,&b,FREE_SETUP,0,false);
	size_t delta = a.bytes - b.bytes;
	if (version != 1) compare(&a,&b,RX_POOL,0,false);
	if (version == 3) {
		assert(a.bytes - b.bytes - delta == a.table);
		if (!idle) printf("v3 RRO page table %zu -> 0 bytes\n",a.table);
	}
	compare(&a,&b,IDLE,0,false);
	memset(a.d.tx_ring[0].desc,0x5a,MTK_WED_TX_RING_SIZE*16);
	memset(b.d.tx_ring[0].desc,0x5a,MTK_WED_TX_RING_SIZE*16);
	compare(&a,&b,RESET,0,false);
	for (int i = 0; i < n; i++) {
		compare(&a,&b,TX_SETUP,i,true);
		if (version != 1) compare(&a,&b,RX_SETUP,i,true);
	}
	f = &a;
	mtk_wed_amsdu_free_buffer(&a.d);
	release(a.hw.wed_amsdu); /* devres owns this C allocation */
	mtk_wed_free_tx_buffer(&a.d);
	mtk_wed_free_tx_rings(&a.d);
	if (version != 1) {
		mtk_wed_free_rx_rings(&a.d);
#ifdef MTK_WDMA_GLO_CFG_RESV_BUFF
		assert(!a.bytes); /* .7 now releases both ring families. */
#else
		assert(a.bytes == n * (MTK_WED_RX_RING_SIZE*16 + MTK_WED_WDMA_RING_SIZE*32));
		if (version == 2 && !idle) {
			printf("v2 dual-band C DMA bytes remaining at detach %zu\n",a.bytes);
			assert(a.bytes == 114688);
		}
		/* Clean the reference fixture after measuring its remaining pages. */
		for (int i = 0; i < n; i++) {
			mtk_wed_free_ring(&a.d,&a.d.rx_ring[i]);
			mtk_wed_free_ring(&a.d,&a.d.tx_wdma[i]);
		}
#endif
	}
	assert(!a.bytes && !a.maps && !a.ntokens);
	f = &b;
	assert(!run(DROP_ALL,0,false));
	assert(!run(DROP_ALL,0,false));
	assert(!b.bytes && !b.maps && !b.ntokens);
	assert(!b.d.tx_buf_ring.first && !b.d.hw_rro.first && !b.hw.wed_amsdu);
	assert(!b.d.tx_buf_ring.desc && !b.d.rx_buf_ring.desc);
	for (int i = 0; i < 2; i++) {
		assert(!b.d.tx_ring[i].desc && !b.d.rx_ring[i].desc);
		assert(!b.d.tx_wdma[i].desc && !b.d.rx_wdma[i].desc);
	}
}

static void fault_matrix(u32 version, enum task op, u32 nbuf)
{
	struct fixture x;
	init(&x,version);
	x.d.wlan.nbuf = nbuf;
	assert(!run(op,0,false));
	u32 attempts = x.attempts;
	assert(!run(DROP_ALL,0,false) && !x.bytes);
	for (u32 i = 1; i <= attempts; i++) {
		init(&x,version);
		x.d.wlan.nbuf = nbuf;
		x.fail_at = i;
		assert(run(op,0,false) == -ENOMEM);
		/* An idle ring already programmed remains until detach. */
		if (op != IDLE) assert(!x.bytes && !x.maps && !x.ntokens && !x.ntrace);
		assert(!run(DROP_ALL,0,false) && !run(DROP_ALL,0,false));
		assert(!x.bytes && !x.maps && !x.ntokens && !x.pins);
		if (op == RX_POOL) assert(x.releases == (i > 1));
		injected++;
	}
}

static void boundaries(void)
{
	struct fixture x;
	init(&x,2);
	assert(run(TX_SETUP,2,false) == -EINVAL);
	assert(run(RX_SETUP,UINT32_MAX,false) == -EINVAL);
	assert(run(TX_SETUP,0,true) == -EINVAL);
	assert(run(RX_SETUP,1,true) == -EINVAL);
	assert(exercise(&x.d,FREE_SETUP,0,NULL,false) == -EINVAL);
	assert(!x.attempts && !x.ntrace);
	x.len = 6143;
	assert(run(RRO_RING,0,false) == -EINVAL);
	x.len++;
	x.dlm = UINT32_MAX - 6142;
	assert(run(RRO_RING,0,false) == -EINVAL);
	x.dlm = UINT32_MAX - 6143;
	assert(!run(RRO_RING,0,false));
	assert(run(RRO_RING,0,false) == -EBUSY);
	assert(!run(DROP_ALL,0,false));
	x.d.wlan.nbuf = 129;
	assert(run(TX_POOL,0,false) == -EINVAL);
	x.d.wlan.nbuf = 7 * MTK_WED_PER_GROUP_PKT;
	assert(run(TX_POOL,0,false) == -EINVAL);
	x.d.wlan.nbuf = 1024;
	x.d.wlan.token_start = 65536 - 1023;
	assert(run(TX_POOL,0,false) == -EINVAL);
	x.d.wlan.token_start--;
	x.head = 129;
	assert(run(TX_POOL,0,false) == -EINVAL && !x.maps && !x.bytes);
	x.bad_map = true;
	assert(run(TX_POOL,0,false) == -ERANGE && !x.maps && !x.bytes);
	x.bad_coherent = true;
	assert(run(TX_SETUP,0,false) == -ERANGE && !x.bytes);
	x.d.wlan.rx_npkt = 65536;
	assert(run(RX_POOL,0,false) == -EINVAL);
	x.d.wlan.rx_npkt = 4096;
	x.d.wlan.rx_size = 1U << 14;
	assert(run(RX_POOL,0,false) == -EINVAL);
	x.d.wlan.rx_size = 1664;
	x.d.wlan.rx_nbuf = x.d.wlan.rx_npkt;
	assert(run(RX_POOL,0,false) == -EINVAL);
	assert(!x.bytes && !x.ntokens && !x.pins);
	init(&x,2);
	assert(!run(IDLE,0,false));
	assert(run(HAS_RX,1,false) == 1 && !run(HAS_RX,2,false));
	void *idle = x.d.rx_wdma[1].desc;
	assert(!run(TX_SETUP,1,false) && x.d.rx_wdma[1].desc == idle);
	u32 allocations = x.attempts;
	assert(!run(TX_SETUP,1,false) && !run(IDLE,0,false));
	assert(x.attempts == allocations);
	assert(!run(DROP_ALL,0,false) && !x.bytes);
	init(&x,2);
	assert(!run(RX_SETUP,0,false));
	x.count *= 2;
	u32 writes = x.ntrace;
	assert(run(RX_SETUP,0,true) == -EINVAL && x.ntrace == writes);
	assert(!run(DROP_ALL,0,false) && !x.bytes);
	init(&x,2);
	x.d.wlan.release_rx_buf = NULL;
	assert(run(RX_POOL,0,false) == -EINVAL && !x.bytes);
	x.d.wlan.init_buf = NULL;
	assert(run(TX_POOL,0,false) == -EINVAL && !x.bytes && !x.maps);
	init(&x,2);
	x.head = 128;
	x.d.wlan.nbuf = 1024;
	x.next = 0U - (x.d.wlan.nbuf * 16 + PAGE_SIZE);
	assert(!run(TX_POOL,0,false)); /* first streaming DMA address is zero */
	assert(x.d.tx_buf_ring.desc[0].buf0 == 0);
	memset(x.d.tx_buf_ring.desc,0x5a,x.d.wlan.nbuf * 16);
	assert(!run(DROP_ALL,0,false) && !x.bytes && !x.maps);
}

static void cycles(u32 count, u32 tokens)
{
	struct fixture x;
	init(&x,2);
	x.count = count;
	x.d.wlan.rx_npkt = tokens;
	for (int i = 0; i < 2; i++) {
		assert(!run(RX_SETUP,i,false));
		assert(x.d.rx_ring[i].size == count && x.window[1] == count);
	}
	for (int i = 0; i < 128; i++) {
		x.ntrace = 0;
		assert(!run(RX_POOL,0,false) && x.ntokens == tokens);
		u32 attempts = x.attempts;
		assert(!run(RX_POOL,0,false) && attempts == x.attempts);
		assert(!run(RESET,0,false));
		assert(!run(DROP_RX,0,false) && !run(DROP_RX,0,false));
		assert(!x.ntokens && x.releases == i+1);
		assert(!run(RX_SETUP,i%2,true));
	}
	printf("RX ring pair + WDMA TX pair + RX BM descriptor bytes (%u,%u) %zu\n",count,tokens,x.peak);
	assert(!run(DROP_ALL,0,false) && !x.bytes);
}

#ifdef MTK_WDMA_GLO_CFG_RESV_BUFF
/* Single attached band can own RX1 without RX0. The v2 engine still
 * needs TX WDMA0. Its second start resets the same allocation. */
static void single_rx1(void)
{
	struct fixture a, b;
	init(&a,2);
	init(&b,2);
	b.bank = 1;
	compare(&a,&b,RX_SETUP,1,false);
	assert(!a.d.rx_ring[0].desc && !a.d.tx_wdma[0].desc);
	compare(&a,&b,IDLE,0,false);
	assert(a.d.tx_wdma[0].desc && b.d.tx_wdma[0].desc);
	void *storage = b.d.tx_wdma[0].desc;
	compare(&a,&b,IDLE,0,false);
	assert(storage == b.d.tx_wdma[0].desc);
	f = &a;
	mtk_wed_free_tx_rings(&a.d);
	mtk_wed_free_rx_rings(&a.d);
	f = &b;
	assert(!run(DROP_ALL,0,false) && !a.bytes && !b.bytes);
}
#endif

int main(void)
{
	for (int v = 1; v <= 3; v++) {
		differential(v,false);
		differential(v,true);
	}
#ifdef MTK_WDMA_GLO_CFG_RESV_BUFF
	single_rx1();
#endif
	boundaries();
	cycles(1536,12288);
	cycles(512,4096);
	fault_matrix(2,TX_POOL,4096);
	fault_matrix(3,AMSDU_POOL,8192);
	fault_matrix(2,RX_POOL,4096);
	fault_matrix(3,RX_POOL,8192);
	fault_matrix(2,RRO_RING,4096);
	fault_matrix(2,IDLE,4096);
	fault_matrix(2,TX_SETUP,4096);
	fault_matrix(2,RX_SETUP,4096);
	printf("DMA PASS %u C/Rust transitions, %u MMIO events, %llu compared bytes, "
	       "%u injected failures, 256 RX reset cycles\n",cases,mmio,(unsigned long long)compared,injected);
}
