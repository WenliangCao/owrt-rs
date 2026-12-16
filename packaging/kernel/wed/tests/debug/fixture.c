// SPDX-License-Identifier: GPL-2.0-only
/* Execute the production Rust, C bridge and 6.12.112 source against the same
 * changing register stream. This fixture cannot verify the kernel or hardware. */
#include <assert.h>
#include <errno.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef uint64_t u64, dma_addr_t, phys_addr_t;
typedef uint32_t u32, __le32;
typedef uint16_t u16, __le16;
typedef uint8_t u8;
#define __packed __attribute__((packed))
#define __aligned(n) __attribute__((aligned(n)))
#define __iomem
#define BIT(n) (1ULL << (n))
#define GENMASK(h,l) ((BIT((h) + 1) - BIT(l)))
#define ARRAY_SIZE(a) (sizeof(a) / sizeof((a)[0]))
#define READ_ONCE(x) (x)
#define WRITE_ONCE(x,v) ((x) = (v))
#define CONFIG_NET_MEDIATEK_SOC_WED 1
struct regmap { u32 index, value; };
static int regmap_read(struct regmap *, u32, u32 *);
static int regmap_write(struct regmap *, u32, u32);
static u32 readl(void *);
#define writel(v,p) assert(0)
#include "mtk_wed_regs.h"
#include "types.inc"

struct seq_file {
	void *private;
	size_t size;
	char text[16384];
};
struct ops {
	int (*show)(struct seq_file *, void *);
	int (*get)(void *, u64 *);
	int (*set)(void *, u64);
	const char *format;
};
struct entry {
	const char *name;
	int mode;
	const struct ops *ops;
	bool proxy;
};
struct dentry {
	struct entry files[8];
	size_t count;
};
struct trace { u32 words[256]; u32 count; };
static struct dentry *current;
static struct trace trace;
static struct mtk_wed_hw *published;
static bool locked, expect_lock, snapshot;
static u32 fail_at, pause_at, seed;
static pthread_mutex_t hw_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_barrier_t pause_point;

static struct mtk_wed_device *wed_linux_attached(int i)
{
	assert(locked);
	return published && published->index == i ? published->wed_dev : NULL;
}

void wed_rs_hw_lock(void)
{
	assert(!pthread_mutex_lock(&hw_lock));
	assert(!locked);
	locked = true;
}

void wed_rs_hw_unlock(void)
{
	assert(locked);
	locked = false;
	assert(!pthread_mutex_unlock(&hw_lock));
}

static u32 sample(u32 id)
{
	assert(!expect_lock || locked);
	assert(trace.count < ARRAY_SIZE(trace.words));
	trace.words[trace.count++] = id;
	if (trace.count == pause_at) {
		pthread_barrier_wait(&pause_point);
		pthread_barrier_wait(&pause_point);
	}
	return (id ^ seed) + trace.count * 0x9e3779b9u;
}

static int regmap_read(struct regmap *map, u32 reg, u32 *v)
{
	u32 value = sample(reg);
	if (trace.count == fail_at)
		return -EIO;
	if (snapshot)
		value = reg == MTK_WED_RX_BM_PTR ? 0xbeef1234 : 0xa355ffff;
	*v = value;
	return 0;
}

static int regmap_write(struct regmap *map, u32 reg, u32 v)
{
	map->index = reg;
	map->value = v;
	return -EIO;
}

static u32 readl(void *p) { return sample(*(u32 *)p); }

int seq_write(struct seq_file *s, const void *p, size_t len)
{
	assert(!expect_lock || locked);
	assert(len < sizeof(s->text) - s->size);
	memcpy(s->text + s->size, p, len);
	s->size += len;
	s->text[s->size] = 0;
	return 0;
}

static void seq_printf(struct seq_file *s, const char *fmt, ...)
{
	char line[256];
	va_list args;
	va_start(args, fmt);
	int n = vsnprintf(line, sizeof(line), fmt, args);
	va_end(args);
	assert(n >= 0 && n < sizeof(line));
	seq_write(s, line, n);
}

void seq_put_decimal_ull(struct seq_file *s, const char *sep, unsigned long long n)
{
	seq_printf(s, "%s%llu", sep, n);
}

static struct dentry *debugfs_create_dir(const char *name, void *unused)
{
	assert(!strcmp(name, "wed1"));
	return current;
}

static void add_file(const char *name, int mode, struct dentry *dir,
		     const struct ops *ops, bool proxy)
{
	assert(dir == current && dir->count < ARRAY_SIZE(dir->files));
	dir->files[dir->count++] = (struct entry){ name, mode, ops, proxy };
}
#define debugfs_create_file_unsafe(n,m,d,v,f) add_file(n,m,d,f,false)
#define debugfs_create_file(n,m,d,v,f) add_file(n,m,d,f,true)
#define debugfs_create_u32(n,m,d,v) add_file(n,m,d,NULL,false)
#define DEFINE_SHOW_ATTRIBUTE(n) static const struct ops n##_fops = { .show = n##_show }
#define DEFINE_DEBUGFS_ATTRIBUTE(n,g,s,f) static const struct ops n = { .get = g, .set = s, .format = f }

#define mtk_wed_hw_add_debugfs reference_add
#if defined(__GNUC__) && !defined(__clang__)
/* C's unchecked wed_r32() can leave val uninitialized. Only the Rust show
 * path sees injected read errors, and GCC can't infer that across calls. */
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wmaybe-uninitialized"
#endif
#include "reference.inc"
#if defined(__GNUC__) && !defined(__clang__)
#pragma GCC diagnostic pop
#endif
#undef mtk_wed_hw_add_debugfs
/* Rename file-static macro products so that both versions can coexist. */
#define wed_txinfo_show test_txinfo_show
#define wed_txinfo_fops test_txinfo_fops
#define wed_rxinfo_show test_rxinfo_show
#define wed_rxinfo_fops test_rxinfo_fops
#define wed_amsdu_show test_amsdu_show
#define wed_amsdu_fops test_amsdu_fops
#define wed_rtqm_show test_rtqm_show
#define wed_rtqm_fops test_rtqm_fops
#define wed_rro_show test_rro_show
#define wed_rro_fops test_rro_fops
static u32 wed_wo_tx_count(struct mtk_wed_hw *hw) { assert(locked); return 2; }
static u32 wed_wo_tx_peak(struct mtk_wed_hw *hw) { assert(locked); return 256; }
#include "bridge.inc"
void mtk_wed_hw_add_debugfs(struct mtk_wed_hw *);

static u32 cases, errors, reads, bytes, interleavings, memory_errors;
struct reader { struct seq_file seq; struct entry file; };

static void *read_file(void *arg)
{
	struct reader *r = arg;
	assert(!r->file.ops->show(&r->seq, NULL));
	return NULL;
}

/* Suspend the reader at its final register access. The detach side must not
 * be able to clear wed_dev until the last access and output are complete. */
static void interleave(struct mtk_wed_hw *h, struct entry entry, u32 final_read)
{
	struct reader r = { .seq.private = h, .file = entry };
	struct mtk_wed_device *saved = h->wed_dev;
	pthread_t reader;

	assert(final_read && saved);
	assert(!pthread_barrier_init(&pause_point, NULL, 2));
	pause_at = final_read;
	trace.count = 0;
	assert(!pthread_create(&reader, NULL, read_file, &r));
	pthread_barrier_wait(&pause_point);
	assert(pthread_mutex_trylock(&hw_lock) == EBUSY);
	pthread_barrier_wait(&pause_point);
	wed_rs_hw_lock();
	h->wed_dev = NULL;
	wed_rs_hw_unlock();
	assert(!pthread_join(reader, NULL));
	assert(!pthread_barrier_destroy(&pause_point));
	assert(!locked && trace.count == final_read && r.seq.size);
	pause_at = 0;
	r.seq.size = trace.count = 0;
	read_file(&r);
	assert(!trace.count && !r.seq.size && !locked);
	h->wed_dev = saved;
	interleavings++;
}

/* Export one synthetic v2 sample only when the observer test supplies a
 * private working directory. Never expose real register or network data. */
static bool export_views;

static void save_view(const char *driver, const char *name, const struct seq_file *s)
{
	char path[64];
	int n = snprintf(path, sizeof(path), "%s-%s", driver, name);
	FILE *out;

	assert(n > 0 && n < sizeof(path));
	out = fopen(path, "wx");
	assert(out && fwrite(s->text, 1, s->size, out) == s->size);
	assert(!fclose(out));
}

static void compare(struct mtk_wed_hw *h, struct entry c, struct entry r)
{
	struct seq_file orig = { .private = h }, candidate = { .private = h };
	trace = (struct trace){};
	expect_lock = false;
	assert(!c.ops->show(&orig, NULL));
	struct trace expected = trace;
	trace = (struct trace){};
	expect_lock = true;
	assert(!r.ops->show(&candidate, NULL));
	assert(!locked && r.proxy);
	assert(!memcmp(&trace, &expected, sizeof(trace)));
	if (orig.size != candidate.size || memcmp(orig.text, candidate.text, orig.size)) {
		fprintf(stderr, "Mismatch for %s v%u\nC\n%s\nRust\n%s\n", c.name,
			h->version, orig.text, candidate.text);
		assert(0);
	}
	assert(h->wed_dev || (!trace.count && !orig.size));
	cases++;
	reads += trace.count;
	bytes += candidate.size;
	if (h->wed_dev && h->wed_dev->tx_ring[0].wpdma && h->wed_dev->tx_ring[1].wpdma &&
	    h->wed_dev->rx_ring[0].wpdma && h->wed_dev->rx_ring[1].wpdma) {
		if (export_views && h->version == 2) {
			save_view("c", c.name, &orig);
			save_view("rust", r.name, &candidate);
		}
		interleave(h, r, trace.count);
	}
	/* Inject each regmap failure, including the last one. */
	for (u32 i = 0; i < expected.count; ++i) {
		if (expected.words[i] >= 0x10000)
			continue; /* MMIO readl() has no error return. */
		fail_at = i + 1;
		trace.count = 0;
		candidate.size = 0;
		assert(r.ops->show(&candidate, NULL) == -EIO);
		assert(!locked && trace.count == fail_at);
		errors++;
	}
	fail_at = 0;
	expect_lock = false;
}

static void attributes(struct mtk_wed_hw *h, const struct ops *c,
		       const struct ops *r, const struct ops *index)
{
	u64 val = 0;
	assert(!strcmp(c->format, r->format) && !strcmp(index->format, "%llu\n"));
	assert(!index->set(h, 0x100000080ull) && !index->get(h, &val) && val == 128);
	for (u32 failure = 0; failure < 2; failure++) {
		u64 left = UINT64_MAX, right = UINT64_MAX;
		fail_at = failure;
		trace.count = 0;
		int ret = c->get(h, &left);
		trace.count = 0;
		assert(r->get(h, &right) == ret && left == right);
		assert(!failure || (ret == -EIO && right == UINT64_MAX));
	}
	fail_at = 0;
	assert(!r->set(h, 0x109abcdefull));
	assert(h->regs->index == 128 && h->regs->value == 0x09abcdef);
}

static void memory(struct mtk_wed_hw *h, const struct entry *m)
{
	struct seq_file s = { .private = h };
	assert(!strcmp(m->name, "memory") && m->mode == 0400 && m->proxy);
	expect_lock = snapshot = true;
	for (u32 run = 0; run < 2; run++) {
		h->wed_dev->running = run;
		trace.count = 0;
		s.size = 0;
		assert(!m->ops->show(&s, NULL) && !locked);
		assert(strstr(s.text, "wo_tx_mapped 2\nwo_tx_peak 256\n"));
		assert(strstr(s.text, "tx_bm_slots 4096\ntx_bm_desc_bytes 65536\n"));
		assert(strstr(s.text, "rx_bm_slots 8192\nrx_bm_desc_bytes 65536\n"));
		assert(strstr(s.text, h->version == 3 ? "rro_bm_slots 65536\nrro_bm_desc_bytes 524288\n" :
						      "rro_bm_slots 0\nrro_bm_desc_bytes 0\n"));
		assert(strstr(s.text, "rro_slots 8192\nrro_desc_bytes 131072\n"));
		assert(strstr(s.text, "wdma_rx1_slots 1024\nwdma_rx1_desc_bytes 32768\n"));
		if (!run) {
			assert(!trace.count && !strstr(s.text, "fifo_depth"));
		} else if (h->version == 1) {
			assert(trace.count == 1 && trace.words[0] == MTK_WED_TX_BM_INTF);
			assert(strstr(s.text, "tx_token_fifo_depth 85\n"));
		} else {
			assert(trace.count == 2 && trace.words[0] == MTK_WED_TX_TKID_INTF);
			assert(trace.words[1] == MTK_WED_RX_BM_PTR);
			if (export_views && h->version == 2)
				save_view("rust", "memory", &s);
			assert(strstr(s.text, "tx_token_fifo_depth 853\nrx_bm_head 48879\nrx_bm_tail 4660\n"));
		}
		if (!run)
			continue;
		u32 expected = trace.count;
		interleave(h, *m, expected);
		for (fail_at = 1; fail_at <= expected; fail_at++) {
			trace.count = 0;
			s.size = 0;
			assert(m->ops->show(&s, NULL) == -EIO);
			assert(!locked && trace.count == fail_at);
			memory_errors++;
		}
		fail_at = 0;
		h->wed_dev->rx_buf_ring.size = 0;
		trace.count = 0;
		s.size = 0;
		assert(!m->ops->show(&s, NULL) && !locked);
		assert(trace.count == 1 && !strstr(s.text, "rx_bm_head"));
		assert(strstr(s.text, "rx_bm_slots 0\nrx_bm_desc_bytes 0\n"));
		h->wed_dev->rx_buf_ring.size = 8192;
	}
	expect_lock = snapshot = false;
}

/* The WLAN attachment can still be non-NULL during a DMA switch. Only
 * publish data when the exact pinned hardware is the live registry slot.
 */
static void unavailable(struct mtk_wed_hw *h, const struct dentry *candidate)
{
	struct mtk_wed_hw other = { .index = h->index };
	struct mtk_wed_device d = { .hw = &other };
	struct seq_file s = { .private = h };

	other.wed_dev = &d;
	assert(h->wed_dev);
	trace.count = 0;
	for (size_t n = 2; n < candidate->count; n++) {
		published = NULL;
		assert(!candidate->files[n].ops->show(&s, NULL));
		published = &other;
		assert(!candidate->files[n].ops->show(&s, NULL));
		assert(!locked && !s.size && !trace.count);
	}
	published = h;
}

int main(int argc, char **argv)
{
	assert(argc == 1 || (argc == 2 && !strcmp(argv[1], "--export-views")));
	export_views = argc == 2;
	struct regmap map = {};
	u32 mmio[0x208 / 4], wifi[4][4];
	const struct mtk_wed_soc_data soc = { .tx_ring_desc_size = 16 };
	struct mtk_wed_hw h = { .index = 1, .regs = &map, .soc = &soc, .wdma = mmio };
	struct mtk_wed_device d = { .hw = &h, .tx_buf_ring.size = 4096, .rx_buf_ring.size = 8192,
		.rro.ring = { .size = 8192, .desc_size = 16 },
		.rx_wdma[1] = { .size = 1024, .desc_size = 32 } };
	for (u32 i = 0; i < ARRAY_SIZE(mmio); ++i)
		mmio[i] = 0x10000 + 4 * i;
	for (u32 i = 0; i < 4; ++i)
		for (u32 j = 0; j < 4; ++j)
			wifi[i][j] = ((2 + i) << 16) + j * 4;
	for (h.version = 1; h.version <= 3; ++h.version) {
		struct dentry c = {}, r = {};
		d.hw_rro.size = h.version == 3 ? 65536 : 0;
		published = &h;
		current = &c;
		reference_add(&h);
		current = &r;
		wed_rs_hw_lock();
		mtk_wed_hw_add_debugfs(&h);
		wed_rs_hw_unlock();
		assert(r.count == c.count + 1);
		for (size_t i = 0; i < c.count; ++i) {
			assert(!strcmp(c.files[i].name, r.files[i].name));
			assert(c.files[i].mode == r.files[i].mode);
		}
		attributes(&h, c.files[1].ops, r.files[1].ops, r.files[0].ops);
		for (u32 mask = 0; mask <= 16; ++mask) {
			seed = mask * 0x3f124aa1u;
			h.wed_dev = mask == 16 ? NULL : &d;
			for (u32 q = 0; q < 2; ++q) {
				d.tx_ring[q].wpdma = (mask & BIT(q)) ? wifi[q] : NULL;
				d.rx_ring[q].wpdma = (mask & BIT(q+2)) ? wifi[q+2] : NULL;
			}
			for (size_t i = 2; i < c.count; ++i)
				compare(&h, c.files[i], r.files[i]);
		}
		h.wed_dev = &d;
		memory(&h, &r.files[c.count]);
		unavailable(&h, &r);
	}
	printf("debugfs: %u comparisons, %u reads, %u bytes, %u injected failures, "
	       "%u snapshot failures, %u detach interleavings\n", cases, reads,
	       bytes, errors, memory_errors, interleavings);
}
