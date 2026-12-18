// SPDX-License-Identifier: GPL-2.0-only
/* Compare the pinned Linux driver with production Rust and bridge.c using
 * synthetic firmware, kernel API calls and CCIF. No MTK device is emulated. */
#include <assert.h>
#include <errno.h>
#include <stddef.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <pthread.h>
#include <stdarg.h>

typedef uint8_t u8;
typedef uint16_t u16, __le16;
typedef uint32_t u32, __le32;
typedef uint64_t u64, dma_addr_t, phys_addr_t;
typedef int irqreturn_t;
typedef int spinlock_t, wait_queue_head_t;
struct page_frag_cache { void *va; };
struct completion { bool done; };
struct mutex { pthread_mutex_t lock; };
struct tasklet_struct { void (*fn)(struct tasklet_struct *); };
struct sk_buff { u8 *head, *data; unsigned int len; struct sk_buff *next; };
struct sk_buff_head { struct sk_buff *first, *last; };
struct resource { u32 start, size; };
struct reserved_mem { u32 base, size; };
struct device_node { unsigned int index; };
struct firmware { const u8 *data; size_t size; };
struct regmap { u32 regs[128]; };
struct device { int unused; };
struct mtk_wed_device;
struct mtk_wed_hw {
	struct mtk_wed_wo *wed_wo;
	struct mtk_wed_device *wed_dev;
	struct device *dev;
	struct device_node *node;
	struct regmap *regs;
	u32 index, version;
};
#define __packed __attribute__((packed))
#define __aligned(n) __attribute__((aligned(n)))
#define __iomem
#define U32_MAX UINT32_MAX
#define BIT(n) (1ULL << (n))
#define GENMASK(h,l) ((BIT((h) + 1) - BIT(l)))
#define FIELD_GET(m,n) (((n) & (m)) >> __builtin_ctzll(m))
#define FIELD_PREP(m,n) ((((u64)(n)) << __builtin_ctzll(m)) & (m))
#define READ_ONCE(x) (x)
#define WRITE_ONCE(x,v) ((x) = (v))
#define ARRAY_SIZE(a) (sizeof(a) / sizeof((a)[0]))
#define ALIGN(n,a) (((n)+(a)-1)&~((a)-1))
#define ARCH_DMA_MINALIGN 128
#define PAGE_SIZE 4096
#define GFP_KERNEL 0
#define GFP_DMA32 0
#define __GFP_ZERO 0
#define __GFP_DIRECT_RECLAIM 0
#define __GFP_COMP 0
#define __GFP_NOWARN 0
#define __GFP_NORETRY 0
#define __GFP_NOMEMALLOC 0
typedef unsigned int gfp_t;
#define cpu_to_le16(x) (x)
#define le16_to_cpu(x) (x)
#define cpu_to_le32(x) (x)
#define le32_to_cpu(x) (x)
#define HZ 100
#define MTK_WED_SCR0 0x100
#define CONFIG_NET_MEDIATEK_SOC_WED 1
#include "public.h"
#include "wo.h"
#include "bridge.h"
struct mtk_wed_device {
	struct mtk_wed_hw *hw;
	struct { void (*update_wo_rx_stats)(struct mtk_wed_device *, struct mtk_wed_wo_rx_stats *); } wlan;
};

struct event { char type; u32 a, b; };
static struct event reference[32768];
static struct mtk_wed_wo_queue_desc *ring[2];
static struct map { u8 *buf; bool rx, cpu; } mapping[520];
static struct regmap ccif, boot, wed;
static struct mtk_wed_hw hw;
static struct mtk_wed_device dev;
static struct device_node regions[] = {{0},{1},{2},{3}};
static struct reserved_mem ram[] = {{0x47d80000, 0x40000}, {0x47dc0000, 0x240000}};
static struct firmware fw;
static struct tasklet_struct *scheduled;
static irqreturn_t (*irq_fn)(int, void *);
static void *irq_data;
static size_t events, expected, checks, allocations, fail_at, live, peak, allocated, high_at;
static size_t images, stats_calls, timeout_calls, masks, downloads, last_state_size;
static bool rust, compare, capable = true, busy, no_reply, bad_reset, bad_boot;
static bool post_during_ack, mt7986;
static u32 ilm = 0x151e0000, reset_mask = 32;
static bool stale_response, fail_notify, bad_image, no_irq, v3, emit_on_kick, invalid_tail;
static u32 cursor, requests, responses, stats_value, irq_count;
static struct mtk_wed_mcu_hdr last_hdr;
static unsigned long jiffies;
static void emit_irq(u32 bits);
static void respond(void);
static void post(u8 event, u16 seq, u16 flags, u32 len, u32 count);

static void record(char type, u32 a, u32 b)
{
	if (!compare)
		return;
	assert(events < ARRAY_SIZE(reference));
	struct event *old = reference + events;
	if (!rust) {
		*old = (struct event){ type, a, b };
	} else if (events >= expected || old->type != type || old->a != a || old->b != b) {
		fprintf(stderr, "event %zu C %c %u %x Rust %c %u %x\n",
			events, old->type, old->a, old->b, type, a, b);
		abort();
	}
	events++;
}

static struct map *resolve(u32 addr, bool rx)
{
	size_t id = addr / 2048;
	assert(id && id < ARRAY_SIZE(mapping) && addr == 2048 * id);
	assert(mapping[id].buf && mapping[id].rx == rx);
	return &mapping[id];
}

static void tx_kick(void)
{
	u32 idx = ccif.regs[0x28 / 4];
	assert(idx < 256);
	struct mtk_wed_wo_queue_desc *desc = &ring[0][idx];
	struct map *m = resolve(desc->buf0, false);
	assert(!m->cpu);
	memcpy(&last_hdr, m->buf, sizeof(last_hdr));
	u16 len = last_hdr.length;
	assert(len >= 32 && len <= 1504 && desc->ctrl == (0xc0000000u | ((u32)len << 16)));
	u32 digest = 0;
	for (unsigned int i = 0; i < len; i++)
		digest = digest * 31 + m->buf[i];
	record('T', desc->ctrl, digest);
	requests++;
	if (rust) {
		/* Executed synchronously under the production TX mutex. */
		assert(wed_wo_tx_count(&hw) == live - 256);
		assert(wed_wo_tx_peak(&hw) == peak - 256);
	}
	if (!busy)
		ccif.regs[0x3c / 4] = idx;
	if (emit_on_kick && (last_hdr.flag & 2))
		respond();
}

static int regmap_write(struct regmap *r, u32 reg, u32 value)
{
	assert(reg < sizeof(r->regs) && !(reg & 3));
	record(r == &boot ? 'B' : r == &wed ? 'S' : 'W', reg, value);
	if (r == &boot && reg == 0x50 && bad_reset && !(value & 32))
		return -EIO;
	if (r == &ccif && reg == 0x0c && fail_notify)
		return -EIO;
	r->regs[reg / 4] = value;
	if (r == &ccif && reg == 0x0c)
		tx_kick();
	if (r == &ccif && reg == 0x14) {
		if (post_during_ack) {
			post_during_ack = false;
			post(3, 0, 0, 56, 1);
			ccif.regs[0x10 / 4] |= 2;
		}
		ccif.regs[0x10 / 4] &= ~value;
	}
	if (r == &ccif && reg == 0x18)
		masks++;
	return 0;
}

static int regmap_read(struct regmap *r, u32 reg, u32 *value)
{
	assert(reg < sizeof(r->regs) && !(reg & 3));
	*value = r->regs[reg / 4];
	if (invalid_tail && r == &ccif && reg == 0x3c)
		*value = UINT32_MAX;
	record(r == &boot ? 'b' : r == &wed ? 's' : 'R', reg, *value);
	return 0;
}

#define readl(p) (abort(), 0u)
#define writel(v,p) abort()
#define wed_w32(d,r,v) regmap_write((d)->hw->regs,r,v)
static u32 wed_r32(struct mtk_wed_device *d, u32 reg)
{
	u32 val;
	regmap_read(d->hw->regs, reg, &val);
	return val;
}
#define MTK_POLL(v,fn,cond,i,t) ({ assert((i)==100 && (t)==4000000); \
	wed.regs[MTK_WED_SCR0/4] = bad_boot; (v) = (fn); (cond) ? 0 : -ETIMEDOUT; })
#define readx_poll_timeout(fn,c,v,cond,i,t) MTK_POLL(v,fn(c),cond,i,t)
#define regmap_read_poll_timeout(r,reg,v,cond,i,t) MTK_POLL(v,wed_r32(&dev,reg),cond,i,t)
#define MODULE_FIRMWARE(name)
#define mtk_wed_get_rx_capa(d) (capable)
#define mtk_wed_is_v3_or_greater(h) ((h)->version >= 3)
#define WARN_ON(x) (x)
#define IS_ERR(p) ((uintptr_t)(p) > (uintptr_t)-4096)
#define PTR_ERR(p) ((int)(intptr_t)(p))
#define unlikely(x) (x)
#define dev_info(d,...) notice(__VA_ARGS__)
#define dev_err(d,...) (timeout_calls++)
static void notice(const char *format, ...)
{
	char line[1600];
	va_list ap;
	va_start(ap, format);
	int len = vsnprintf(line, sizeof(line), format, ap);
	va_end(ap);
	assert(len >= 0 && (size_t)len < sizeof(line));
	u32 digest = 0;
	for (int i = 0; i < len; i++)
		digest = digest * 31 + (u8)line[i];
	record('L', len, digest);
}
#define dev_notice(d,...) notice(__VA_ARGS__)
#define of_node_put(np) ((void)(np))
#define of_device_is_compatible(np,name) (!v3 && !mt7986 && !strcmp(name,"mediatek,mt7981-wed"))
#define syscon_regmap_lookup_by_phandle(np,name) ((name) ? &boot : &ccif)
#define irq_of_parse_and_map(np,n) 9
#define resource_size(res) ((res)->size)
#define of_reserved_mem_lookup(np) (&ram[(np)->index])
static struct device_node *of_parse_phandle(struct device_node *node, const char *name, int n)
{
	if (!strcmp(name, "memory-region")) {
		assert(n == 0 || n == 1);
		return &regions[n];
	}
	if (!strcmp(name, "mediatek,wo-ccif"))
		return &regions[2];
	assert(!strcmp(name, "mediatek,wo-ilm"));
	return &regions[3];
}
static int of_property_match_string(struct device_node *node, const char *prop, const char *name)
{
	assert(!strcmp(prop, "memory-region-names"));
	return !strcmp(name, "wo-emi") ? 0 : !strcmp(name, "wo-data") ? 1 : -ENOENT;
}
static int of_address_to_resource(struct device_node *np, int n, struct resource *res)
{
	assert(np->index == 3 && n == 0);
	*res = (struct resource){ ilm, 0x8000 };
	return 0;
}
#define devm_ioremap(d,start,len) ((void *)(uintptr_t)(start))
#define ioremap(start,len) ((void *)(uintptr_t)(start))
#define iounmap(p) ((void)(p))
static void memcpy_toio(void *dst, const u8 *src, size_t len)
{
	assert(src >= fw.data && src + len <= fw.data + fw.size);
	record('D', (uintptr_t)dst, len);
	record('F', src - fw.data, src[0]);
	downloads++;
}
static int request_firmware(const struct firmware **out, const char *name, struct device *device)
{
	const char *expected_name = MT7981_FIRMWARE_WO;
	if (mt7986)
		expected_name = hw.index ? MT7986_FIRMWARE_WO1 : MT7986_FIRMWARE_WO0;
	if (v3)
		expected_name = hw.index ? MT7988_FIRMWARE_WO1 : MT7988_FIRMWARE_WO0;
	assert(!strcmp(name, expected_name));
	*out = &fw;
	images++;
	return 0;
}
static void release_firmware(const struct firmware *image)
{
	if (image) {
		assert(images > 0 && image == &fw);
		images--;
	}
}

static void *zalloc(size_t len)
{
	if (++allocations == fail_at)
		return NULL;
	void *ptr = calloc(1, len);
	assert(ptr);
	allocated++;
	if (allocations == 1 && rust)
		last_state_size = len;
	return ptr;
}
static void free_object(void *ptr)
{
	assert(allocated);
	allocated--;
	free(ptr);
}
#define kzalloc(len,flags) zalloc(len)
#define devm_kzalloc(dev,len,flags) zalloc(len)
#define kfree(ptr) free_object(ptr)
static void *alloc_ring(size_t len, u64 *addr)
{
	assert(len == 8192);
	u32 dir = !!ring[0];
	assert(!ring[dir]);
	if (++allocations == fail_at)
		return NULL;
	*addr = 0xa00000u + dir * 8192u;
	if (allocations == high_at)
		*addr |= 1ull << 32;
	ring[dir] = aligned_alloc(32, len);
	assert(ring[dir]);
	memset(ring[dir], 0, len);
	return ring[dir];
}
#define dma_alloc_coherent(d,len,addr,flags) alloc_ring(len,addr)
#define dmam_alloc_coherent(d,len,addr,flags) alloc_ring(len,addr)
static void dma_free_coherent(struct device *device, size_t len, void *ptr, u64 addr)
{
	u32 dir = ((u32)addr - 0xa00000u) / 8192u;
	assert(dir < 2 && ring[dir] && ring[dir] == ptr);
	assert(!irq_fn && !scheduled);
	assert(!rust || !(boot.regs[0x50 / 4] & reset_mask));
	free(ring[dir]);
	ring[dir] = NULL;
}
enum dma_data_direction { DMA_TO_DEVICE, DMA_FROM_DEVICE };
static void *frag(size_t len)
{
	assert(len == (rust ? 1536 : 1504));
	if (++allocations == fail_at)
		return NULL;
	u8 *data = malloc(len);
	assert(data);
	memset(data, 0xa5, len);
	return data;
}
#define page_frag_alloc(c,len,f) frag(len)
#define page_frag_alloc_align(c,len,f,a) frag(len)
#define page_frag_free(ptr) free(ptr)
#define skb_free_frag(ptr) free(ptr)
#define page_frag_cache_drain(c) ((void)(c))
/* Each mock page owns an independent byte range with a reference count. */
struct page { u8 *data; size_t size; unsigned int refs; };
static struct page pool[260];
static size_t page_allocations, fail_page_at, page_refs;
static bool small_pages, no_pages;
static struct page *alloc_pages(gfp_t flags, unsigned int order)
{
	if (no_pages || (small_pages && order) || ++page_allocations == fail_page_at)
		return NULL;
	for (unsigned int i = 0; i < ARRAY_SIZE(pool); i++) {
		struct page *p = &pool[i];
		if (p->refs)
			continue;
		p->refs = 1;
		page_refs++;
		p->size = PAGE_SIZE << order;
		p->data = malloc(p->size);
		assert(p->data);
		memset(p->data, 0xa5, p->size);
		return p;
	}
	abort();
}
static struct page *virt_to_head_page(const u8 *ptr)
{
	uintptr_t addr = (uintptr_t)ptr;
	for (unsigned int i = 0; i < ARRAY_SIZE(pool); i++) {
		struct page *p = &pool[i];
		if (p->refs && addr - (uintptr_t)p->data <= p->size - 1536)
			return p;
	}
	abort();
}
static void get_page(struct page *page)
{
	assert(page->refs);
	page->refs++;
	page_refs++;
}
static void put_page(struct page *page)
{
	assert(page->refs && page_refs);
	if (!--page->refs)
		free(page->data);
	page_refs--;
}
#define get_order(n) 3
#define page_address(p) (p)->data
#define page_size(p) (p)->size
#define SKB_WITH_OVERHEAD(n) ((n)-320)
static u64 dma_map_single(struct device *device, void *buf, size_t len, enum dma_data_direction dir)
{
	if (rust) {
		if (++allocations == fail_at)
			return UINT64_MAX;
		assert(len == 1536 && virt_to_head_page(buf));
		for (unsigned int i = 1; i < ARRAY_SIZE(mapping); i++) {
			uintptr_t a = (uintptr_t)mapping[i].buf, b = (uintptr_t)buf;
			assert(!a || a + len <= b || b + len <= a);
		}
	}
	for (unsigned int i = 1; i < ARRAY_SIZE(mapping); i++) {
		if (mapping[i].buf)
			continue;
		mapping[i] = (struct map){ buf, dir == DMA_FROM_DEVICE, false };
		live++;
		if (live > peak)
			peak = live;
		return (i * 2048) | (allocations == high_at ? 1ull << 32 : 0);
	}
	abort();
}
#define dma_mapping_error(d,addr) ((addr) == UINT64_MAX)
static void dma_unmap_single(struct device *device, u64 addr, size_t len, enum dma_data_direction dir)
{
	struct map *m = resolve((u32)addr, dir == DMA_FROM_DEVICE);
	assert(live && !m->cpu && (!rust || len == 1536));
	m->buf = NULL;
	live--;
}
static void sync_dma(u64 addr, size_t len, enum dma_data_direction dir, bool cpu)
{
	struct map *m = resolve(addr, dir == DMA_FROM_DEVICE);
	assert(m->cpu != cpu);
	assert(!rust || len == 1536);
	m->cpu = cpu;
}
#define dma_sync_single_for_cpu(d,a,len,dir) sync_dma(a,len,dir,true)
#define dma_sync_single_for_device(d,a,len,dir) sync_dma(a,len,dir,false)
#define wmb() ((void)0)
#define dma_rmb() ((void)0)

#define spin_lock_init(p) (*(p)=0)
#define spin_lock_bh(p) assert(!(*(p))++)
#define spin_unlock_bh(p) assert((*(p))-- == 1)
#define spin_lock_irqsave(p,f) do { f=0; spin_lock_bh(p); } while (0)
#define spin_unlock_irqrestore(p,f) do { assert(!(f)); spin_unlock_bh(p); } while (0)
#define mutex_init(p) assert(!pthread_mutex_init(&(p)->lock,NULL))
#define mutex_lock(p) assert(!pthread_mutex_lock(&(p)->lock))
#define mutex_unlock(p) assert(!pthread_mutex_unlock(&(p)->lock))
#define init_completion(p) ((p)->done = false)
#define reinit_completion(p) init_completion(p)
#define complete(p) ((p)->done = true)
static int wait_for_completion_timeout(struct completion *p, int ticks)
{
	assert(ticks == 20 * HZ);
	if (!p->done && !no_reply)
		respond();
	return p->done;
}
#define init_waitqueue_head(p) (*(p)=0)
#define wake_up(p) ((void)(p))
#define time_is_after_jiffies(t) ((t)>jiffies)
#define wait_event_timeout(p,condition,ticks) do { \
	assert((ticks)==20*HZ); if (!(condition) && !no_reply) respond(); } while (0)
#define tasklet_setup(p,cb) ((p)->fn=(cb))
#define from_tasklet(var,ptr,member) ((__typeof__(var))((u8 *)(ptr)-offsetof(__typeof__(*(var)),member)))
#define tasklet_schedule(p) (scheduled = (p))
#define tasklet_kill(p) (scheduled = NULL)
#define tasklet_disable(p) (scheduled = NULL)
#define disable_irq(irq) ((void)(irq))
#define IRQ_HANDLED 1
#define IRQF_TRIGGER_HIGH 4
#define KBUILD_MODNAME "wo"
static int request_irq(int irq, irqreturn_t (*fn)(int, void *), int flags,
		       const char *name, void *arg)
{
	assert(!irq_fn && irq == 9 && flags == IRQF_TRIGGER_HIGH);
	if (no_irq)
		return -EBUSY;
	irq_fn = fn;
	irq_data = arg;
	return 0;
}
static void free_irq(int irq, void *arg)
{
	assert(irq_fn && irq_data == arg && irq == 9);
	irq_fn = NULL;
	irq_data = NULL;
}
#define devm_request_irq(dev,...) request_irq(__VA_ARGS__)
#define devm_free_irq(dev,...) free_irq(__VA_ARGS__)

static struct sk_buff *build_skb(u8 *data, int size)
{
	struct sk_buff *skb = calloc(1, sizeof(*skb));
	assert(skb && data);
	skb->head = skb->data = data;
	return skb;
}
#define alloc_skb(len,f) build_skb(malloc(len),len)
#define skb_reserve(skb,n) ((skb)->data += (n))
#define skb_push(skb,n) ((skb)->len += (n), (skb)->data -= (n))
#define skb_pull(skb,n) do { (skb)->data += (n); (skb)->len -= (n); } while (0)
#define __skb_put(skb,n) ((skb)->len += (n))
#define skb_put_data(skb,p,n) do { memcpy((skb)->data,p,n); (skb)->len += (n); } while (0)
#define skb_queue_head_init(p) ((p)->first = (p)->last = NULL)
#define skb_queue_empty(p) (!(p)->first)
static void skb_queue_tail(struct sk_buff_head *q, struct sk_buff *skb)
{
	if (q->last)
		q->last->next = skb;
	else
		q->first = skb;
	q->last = skb;
}
static struct sk_buff *skb_dequeue(struct sk_buff_head *q)
{
	struct sk_buff *skb = q->first;
	if (skb && !(q->first = skb->next))
		q->last = NULL;
	return skb;
}
static void dev_kfree_skb(struct sk_buff *skb)
{
	if (skb) {
		free(skb->head);
		free(skb);
	}
}
static u32 get_unaligned_le32(u8 *src)
{
	u32 val;
	memcpy(&val, src, sizeof(val));
	return val;
}

#define mtk_wed_wo_init orig_init
#define mtk_wed_wo_deinit orig_deinit
#define mtk_wed_mcu_msg_update orig_update
#define mtk_wed_mcu_send_msg orig_send
#include "upstream.inc"
#undef mtk_wed_wo_init
#undef mtk_wed_wo_deinit
#undef mtk_wed_mcu_msg_update
#undef mtk_wed_mcu_send_msg
#include "bridge.inc"

static void stats(struct mtk_wed_device *d, struct mtk_wed_wo_rx_stats *s)
{
	assert(d == &dev);
	stats_calls++;
	stats_value = s->rx_byte_cnt;
	record('U', s->wlan_idx, s->rx_byte_cnt);
}
static void emit_irq(u32 bits)
{
	ccif.regs[0x10 / 4] |= bits;
	assert(irq_fn && irq_fn(9, irq_data) == IRQ_HANDLED);
	irq_count++;
	for (int n = 0; scheduled; n++) {
		assert(n < 3);
		struct tasklet_struct *t = scheduled;
		scheduled = NULL;
		t->fn(t);
	}
}
static void post(u8 event, u16 seq, u16 flags, u32 len, u32 count)
{
	cursor = (cursor + 1) & 255;
	struct mtk_wed_wo_queue_desc *d = &ring[1][cursor];
	assert(d->ctrl == (0x40000000u | (1504u << 16)));
	struct map *m = resolve(d->buf0, true);
	assert(!m->cpu);
	memset(m->buf, 0, len < 1504 ? len : 1504);
	struct mtk_wed_mcu_hdr h = { .cmd = event, .seq = seq, .flag = flags, .length = len };
	memcpy(m->buf, &h, sizeof(h));
	u32 words[6] = { count, 123, 456, 789, 101112, 131415 };
	memcpy(m->buf + 32, words, sizeof(words));
	d->ctrl = 0xc0000000u | (len << 16);
	responses++;
}
static void respond(void)
{
	assert(last_hdr.seq && (last_hdr.flag & 2));
	if (stale_response)
		post(last_hdr.cmd, last_hdr.seq - 1, 1, 56, 1);
	post(last_hdr.cmd, last_hdr.seq, 1, 56, 1);
	emit_irq(2);
}
static void prepare(void)
{
	assert(!live && !irq_fn && !scheduled && !ring[0] && !ring[1]);
	assert(!page_refs && !images && !allocated && !hw.wed_wo);
	page_allocations = 0;
	ccif = boot = wed = (struct regmap){};
	hw = (struct mtk_wed_hw){ .wed_dev = &dev, .regs = &wed, .version = v3 ? 3 : 2 };
	dev = (struct mtk_wed_device){ .hw = &hw, .wlan.update_wo_rx_stats = stats };
	events = peak = allocations = requests = responses = cursor = downloads = 0;
	stats_calls = stats_value = irq_count = timeout_calls = masks = 0;
	static u8 image[204] __aligned(4);
	memset(image, 0, sizeof(image));
	memcpy(image, "abcdefghi", 9);
	u32 starts[] = { 0x151e0000, 0x47d80000, 0x47dc0000 };
	for (unsigned int i = 0; i < 3; i++) {
		struct mtk_wed_fw_region r = { .addr = starts[i], .len = 3 };
		memcpy(image + 48 + 40*i, &r, 40);
	}
	fw = (struct firmware){ image, v3 ? 164 : 204 };
	image[fw.size - 34] = v3 ? 2 : 3;
	if (bad_image)
		image[148] = 99;
	checks++;
}
static void detach(void)
{
	if (rust) {
		assert(mtk_wed_wo_stop_cpu(hw.wed_wo));
		mtk_wed_wo_deinit(&hw);
		mtk_wed_wo_deinit(&hw);
		assert(!wed_wo_tx_count(&hw) && !wed_wo_tx_peak(&hw));
	} else {
		orig_deinit(&hw);
		free_object(hw.wed_wo->q_rx.entry);
		free_object(hw.wed_wo->q_tx.entry);
		free_object(hw.wed_wo);
		hw.wed_wo = NULL;
	}
	assert(!irq_fn && !scheduled && !live && !allocated && !images && !hw.wed_wo);
	assert(!page_refs);
}
static int send_msg(int cmd, const void *bytes, int len, bool wait)
{
	return (rust ? mtk_wed_mcu_send_msg : orig_send)(hw.wed_wo, 1, cmd, bytes, len, wait);
}
static void differential(void)
{
	prepare();
	compare = true;
	assert(!(rust ? mtk_wed_wo_init : orig_init)(&hw));
	assert(downloads == 3 && !images && live == (rust ? 260 : 512));
	assert(ccif.regs[0x24 / 4] == 256 && ccif.regs[0x54 / 4] == 256);
	u8 msg[1472];
	memset(msg, 0x81, sizeof(msg));
	for (int i = 0; i < 768; i++) {
		int cmd = i % 25;
		int len = i == 0 ? sizeof(msg) : i % 77;
		stale_response = !(i % 57);
		emit_on_kick = !(i % 3);
		assert(!send_msg(cmd, msg, len, i % 4 != 1));
	}
	emit_on_kick = stale_response = false;
	assert(live == (rust ? 260 : 512));
	assert(stats_calls && stats_value == 789);
	post(1, 0, 0, 45, 0x00636261);
	post(2, 0, 0, 48, 0x12345678);
	post(3, 0, 0, 56, 1);
	emit_irq(2);
	no_reply = true;
	assert(send_msg(14, msg, 1, true) == -ETIMEDOUT && timeout_calls == 1);
	no_reply = false;
	assert(!(rust ? mtk_wed_mcu_msg_update : orig_update)(&dev, 6, msg, 17));
	busy = true;
	for (int n = 0; n < 255; n++)
		assert(!send_msg(5, msg, 1, false));
	assert(send_msg(5, msg, 1, false) == -ENOMEM);
	assert(live == 512);
	busy = false;
	ccif.regs[0x3c / 4] = ccif.regs[0x28 / 4];
	assert(!send_msg(0, NULL, 0, true));
	assert(live == (rust ? 281 : 512));
	assert(!send_msg(0, NULL, 0, true));
	assert(live == (rust ? 260 : 512));
	emit_irq(0x80);
	assert(ccif.regs[0x18 / 4] == 2);
	compare = false;
	if (rust) {
		assert(events == expected);
		printf("WO differential %zu events, %u sends, %u RX messages, %u IRQs\n",
		       events, requests, responses, irq_count);
	} else {
		expected = events;
	}
	printf("WO %s mappings idle=%d saturated=%zu, slots per direction=256\n",
	       rust ? "Rust" : "C", rust ? 260 : 512, peak);
	detach();
}
/* Independent model of the peer's outstanding queue. Vary batch sizes,
 * stale indices, allocation failures and ring wrap. No two in-flight
 * descriptors may name the same mapping or have modified payloads. */
static void tx_batches(void)
{
	struct { u32 addr, value; } pending[256] = {};
	u32 guard = 0, guard_payload = 0;
	bool in_use[ARRAY_SIZE(mapping)] = {};
	u32 seed = 0x829a3a2e;
	u8 head = 0, tail = 0;
	bool guard_live = false;

	prepare();
	assert(!mtk_wed_wo_init(&hw));
	busy = true;
	for (u32 i = 0; i < 100000; i++) {
		seed = seed * 1664525 + 1013904223;
		u8 n = head - tail;
		u8 batch = seed >> 24;
		if (!(seed & 0x1f) && n < 255) {
			ccif.regs[0x3c / 4] = (head + 1) & 255;
			assert(send_msg(14, &i, sizeof(i), false) == -EIO);
			ccif.regs[0x3c / 4] = tail;
		}
		if ((seed & 0x3f) == 1 || n == 255) {
			if (n == 255)
				assert(send_msg(14, &i, sizeof(i), false) == -ENOMEM);
			u8 retired = batch % (n + 1);
			if (n == 255 && !retired)
				retired = 1;
			while (retired--) {
				tail++;
				u32 addr = pending[tail].addr, value;
				struct map *m = resolve(addr, false);
				assert(ring[0][tail].buf0 == addr && in_use[addr / 2048]);
				memcpy(&value, m->buf + 32, sizeof(value));
				assert(!m->cpu && value == pending[tail].value);
				if (guard_live) {
					assert(guard != addr && in_use[guard / 2048]);
					in_use[guard / 2048] = false;
				}
				guard = addr;
				guard_payload = value;
				guard_live = true;
			}
			ccif.regs[0x3c / 4] = tail;
		}
		n = head - tail;
		size_t tx_maps = live - 256;
		size_t depth = tx_maps - 1;
		if (n == depth) {
			fail_at = allocations + 1;
			assert(send_msg(14, &i, sizeof(i), false) == -ENOMEM);
			assert(ccif.regs[0x28 / 4] == head);
			fail_at = 0;
		}
		assert(!send_msg(14, &i, sizeof(i), false));
		head++;
		u32 addr = ring[0][head].buf0;
		assert(!in_use[addr / 2048]);
		n = head - tail;
		tx_maps = live - 256;
		assert(tx_maps <= 256 && tx_maps >= (size_t)n + 1);
		if (guard_live) {
			u32 value;
			struct map *m = resolve(guard, false);
			memcpy(&value, m->buf + 32, sizeof(value));
			assert(!m->cpu && ring[0][tail].buf0 == guard && value == guard_payload);
		}
		in_use[addr / 2048] = true;
		pending[head].addr = addr;
		pending[head].value = i;
	}
	busy = false;
	ccif.regs[0x3c / 4] = head;
	assert(!send_msg(0, NULL, 0, true));
	assert(live >= 260 && live <= 281);
	assert(!send_msg(0, NULL, 0, true));
	assert(live == 260 && peak == 512);
	detach();
	puts("WO 100000 batched TX commands, in-flight descriptor and payload ownership OK");
}
/* Deliver another completion after the queue looks empty, before the RX
 * channel ACK clears both notifications. Assume a coalescing status bit. */
static void ack_race(void)
{
	prepare();
	assert(!(rust ? mtk_wed_wo_init : orig_init)(&hw));
	post(3, 0, 0, 56, 1);
	post_during_ack = true;
	emit_irq(2);
	assert(!post_during_ack && !ccif.regs[0x10 / 4]);
	assert(stats_calls == (rust ? 2 : 1));
	printf("WO ACK race, %s handled %zu of 2 notifications before next IRQ\n",
	       rust ? "Rust" : "C", stats_calls);
	emit_irq(2);
	assert(stats_calls == 2);
	detach();
}

static void *sender(void *arg)
{
	for (unsigned int i = 0; i < 4096; i++)
		assert(!send_msg(6, &i, sizeof(i), true));
	return NULL;
}
/* Saturate the base queue, deny all new pages, then let the peer retire
 * only one command. Reuse must work before allocation can succeed again. */
static void memory_pressure(void)
{
	prepare();
	assert(!mtk_wed_wo_init(&hw));
	no_pages = busy = true;
	for (int i = 0; i < 3; i++)
		assert(!send_msg(5, NULL, 0, false));
	assert(send_msg(5, NULL, 0, false) == -ENOMEM);
	assert(live == 260 && page_refs == 260 && ccif.regs[0x28 / 4] == 3);
	ccif.regs[0x3c / 4] = 1;
	assert(!send_msg(5, NULL, 0, false));
	assert(send_msg(5, NULL, 0, false) == -ENOMEM);
	assert(live == 260 && page_refs == 260 && ccif.regs[0x28 / 4] == 4);
	no_pages = false;
	high_at = allocations + 1;
	assert(send_msg(5, NULL, 0, false) == -EINVAL);
	assert(live == 260 && page_refs == 260 && ccif.regs[0x28 / 4] == 4);
	high_at = 0;
	assert(!send_msg(5, NULL, 0, false));
	assert(live == 261 && page_refs == 262 && ccif.regs[0x28 / 4] == 5);
	high_at = allocations + 1;
	assert(send_msg(5, NULL, 0, false) == -EINVAL);
	assert(live == 261 && page_refs == 262 && ccif.regs[0x28 / 4] == 5);
	high_at = 0;
	assert(!send_msg(5, NULL, 0, false));
	busy = false;
	ccif.regs[0x3c / 4] = 6;
	assert(!send_msg(0, NULL, 0, true));
	assert(!send_msg(0, NULL, 0, true));
	assert(live == 260 && page_refs == 260);
	detach();
}

static void failure_and_recovery(void)
{
	small_pages = true;
	for (fail_page_at = 1; fail_page_at <= 130; fail_page_at++) {
		prepare();
		assert(mtk_wed_wo_init(&hw) == -ENOMEM);
	}
	fail_page_at = 0;
	small_pages = false;
	for (fail_at = 1; fail_at <= 264; fail_at++) {
		prepare();
		assert(mtk_wed_wo_init(&hw) == -ENOMEM);
	}
	fail_at = 0;
	for (high_at = 3; high_at <= 264; high_at++) {
		prepare();
		assert(mtk_wed_wo_init(&hw) == -EINVAL);
	}
	high_at = 0;
	no_irq = true;
	prepare();
	assert(mtk_wed_wo_init(&hw) == -EBUSY);
	no_irq = false;
	bad_image = true;
	prepare();
	assert(mtk_wed_wo_init(&hw) == -EINVAL && !downloads);
	bad_image = false;
	bad_boot = true;
	prepare();
	assert(mtk_wed_wo_init(&hw) == -ETIMEDOUT);
	bad_reset = true;
	prepare();
	assert(mtk_wed_wo_init(&hw) == -EHWPOISON);
	assert(hw.wed_wo && !irq_fn && !scheduled && live == 260);
	mtk_wed_wo_deinit(&hw);
	assert(hw.wed_wo && live == 260);
	assert(wed_wo_tx_count(&hw) == 4 && wed_wo_tx_peak(&hw) == 4);
	bad_reset = bad_boot = false;
	detach();
	v3 = true;
	prepare();
	assert(!mtk_wed_wo_init(&hw) && downloads == 2);
	detach();
	v3 = false;
	prepare();
	assert(!mtk_wed_wo_init(&hw) && downloads == 2);
	assert(send_msg(0, NULL, -1, true) == -EINVAL);
	assert(send_msg(0, NULL, 1, true) == -EINVAL);
	assert(send_msg(0, "x", 1473, true) == -ENOMEM);
	capable = false;
	assert(!mtk_wed_mcu_msg_update(&dev, 0, NULL, 0));
	capable = true;
	invalid_tail = true;
	assert(send_msg(0, NULL, 0, true) == -EIO);
	invalid_tail = false;
	busy = true;
	for (int i = 0; i < 3; i++)
		assert(!send_msg(1, NULL, 0, false));
	fail_at = allocations + 1;
	assert(send_msg(1, NULL, 0, false) == -ENOMEM);
	fail_at = 0;
	busy = false;
	ccif.regs[0x3c / 4] = 3;
	for (int i = 0; i < 256; i++)
		post(3, 0, 0, i & 1 ? 0 : 1505, 1);
	emit_irq(2);
	assert(!stats_calls && ccif.regs[0x58/4] == UINT32_MAX);
	post(3, 0, 0, 56, 1);
	emit_irq(2);
	assert(stats_calls == 1);
	pthread_t workers[4];
	for (size_t i = 0; i < 4; i++)
		assert(!pthread_create(&workers[i], NULL, sender, NULL));
	for (size_t i = 0; i < 16384; i++)
		assert(wed_wo_tx_count(&hw) == 4 && wed_wo_tx_peak(&hw) == 4);
	for (size_t i = 0; i < 4; i++)
		assert(!pthread_join(workers[i], NULL));
	assert(requests == 3 + 4*4096 && live == 260);
	fail_notify = true;
	assert(send_msg(1, NULL, 0, true) == -EIO);
	fail_notify = false;
	assert(send_msg(1, NULL, 0, false) == -EIO);
	bad_reset = true;
	assert(!mtk_wed_wo_stop_cpu(hw.wed_wo));
	assert(!irq_fn && !scheduled && live == 260);
	assert(send_msg(1, NULL, 0, false) == -ENODEV);
	bad_reset = false;
	detach();
}
/* Separate process per SoC boot. Compare cold attachment for each WO. Then
 * attach each pair in both orders, sharing the driver's loader state. */
static void boot_fixture(int soc, unsigned int index, const char *path, bool second)
{
	mt7986 = soc == 7986;
	v3 = soc == 7988;
	assert(index == 0 || mt7986 || v3);
	assert(index <= 1 || (v3 && index == 2));
	ilm = 0x151e0000 + index * (v3 ? 0x100000 : 0x10000);
	if (mt7986) {
		ram[0].base = 0x4fd00000 + index * 0x40000;
		ram[1].base = 0x4fd80000;
	}
	if (v3) {
		ram[0].base = 0x4f600000 + index * 0x40000;
		ram[1] = (struct reserved_mem){ 0x4f700000, 0x800000 };
	}
	reset_mask = mt7986 && index ? 1 : 32;
	u32 entry = mt7986 && index ? 0x64 : 0x60;
	u32 neighbour = reset_mask == 1 ? 32 : 1;
	FILE *f = fopen(path, "rb");
	assert(f && !fseek(f, 0, SEEK_END));
	long len = ftell(f);
	assert(len > 0 && len <= 2455072 && !fseek(f, 0, SEEK_SET));
	u8 *bytes = malloc(len);
	assert(bytes && fread(bytes, 1, len, f) == (size_t)len && !fclose(f));
	for (unsigned int mode = 0; mode < 2; mode++) {
		rust = mode;
		prepare();
		fw = (struct firmware){ bytes, len };
		hw.index = index;
		boot.regs[0x50 / 4] = neighbour;
		compare = !second && index < 2;
		int err = (rust ? mtk_wed_wo_init : orig_init)(&hw);
		if (index == 2) {
			/* No supplied image targets WO2's dedicated ILM and EMI. */
			assert(err == -EINVAL && downloads == 0);
		} else if (second && !rust) {
			/* The C loader retains the other WO's EMI window. It already
			 * wrote the ILM section before discovering the mismatch. */
			assert(err == -EINVAL && downloads == 1);
		} else {
			assert(!err && !images && downloads == (second || v3 ? 2 : 3));
			assert(boot.regs[entry / 4] == ram[0].base >> 16);
			assert(boot.regs[0x50 / 4] == (reset_mask | neighbour));
			if (!rust)
				expected = events;
			else if (compare)
				assert(events == expected);
		}
		printf("WO MT%d #%u %s %s loader rc=%d copies=%zu events=%zu\n",
		       soc, index, second ? "second" : "cold", rust ? "Rust" : "C",
		       err, downloads, events);
		compare = false;
		if (hw.wed_wo)
			detach();
		assert(!live && !allocated && !images && !irq_fn && !scheduled);
		if (rust)
			assert(boot.regs[0x50 / 4] == neighbour);
	}
	free(bytes);
}

int main(int argc, char **argv)
{
	if (argc != 1) {
		assert(argc == 4 || argc == 5);
		int soc = atoi(argv[1]);
		unsigned int index = atoi(argv[2]);
		boot_fixture(soc, index, argv[3], false);
		if (argc == 5)
			boot_fixture(soc, index ^ 1, argv[4], true);
		return 0;
	}
	differential();
	ack_race();
	rust = true;
	differential();
	ack_race();
	failure_and_recovery();
	memory_pressure();
	tx_batches();
	small_pages = true;
	memory_pressure();
	tx_batches();
	assert(!page_refs);
	printf("WO %zu fixtures, Rust state %zu bytes, 4x4096 concurrent command submissions\n",
	       checks, last_state_size);
	return 0;
}
