// SPDX-License-Identifier: GPL-2.0-only
/* Host-only MMIO recorder. Both implementations run against identical inputs. */
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef uint8_t u8;
typedef uint16_t u16, __le16;
typedef uint32_t u32, __le32;
typedef uint64_t u64, dma_addr_t, phys_addr_t;
#define __iomem
#define __packed __attribute__((packed))
#define __aligned(n) __attribute__((aligned(n)))
#define ARRAY_SIZE(a) (sizeof(a) / sizeof(*(a)))
#define WRITE_ONCE(var, val) ((var) = (val))
#define U8_MAX UINT8_MAX
#define CONFIG_NET_MEDIATEK_SOC_WED 1
#define BIT(n) (1UL << (n))
#define GENMASK(h, l) ((2UL << (h)) - BIT(l))
#define FIELD_PREP(m, n) ((u32)((((u64)(n)) << __builtin_ctzl(m)) & (m)))
#define cpu_to_le32(n) (n)
#define MTK_WED_MODULE_ID_WO 1
#include "mtk_wed_regs.h"
#include "declarations.h"

struct device { struct device_node *of_node; };
struct mtk_eth { struct device *dev; };
struct regmap { u32 id; };
typedef struct mtk_wed_device Device;

enum trial { OK, SLOW, STUCK_FILL, NO_RX, NO_WO, NO_PCIE, NO_STA, NO_QMEM,
	     TABLE_DELAY, TABLE_LAST, TABLE_STUCK, RESTART, WDMA_OOM, RESET_STUCK, TX_BM_STUCK, ROUTE_STUCK,
	     ROUTE_WRITE_ERR, ROUTE_READ_ERR, STALE_HEAD, INVALID_WINDOWS };
struct event { u32 op, reg, value, mask; };
static struct event expected[196608];
static size_t pos, count, total, cases;
static struct {
	enum trial trial;
	bool compare, custom;
	u32 version, variant, posts, irq_status, irq_mask;
	u32 ring_size, windows[8][4], busy, table, heads, enables, bm_tail;
	u32 tx_resets, address_writes, session_writes;
	u64 now;
} f;

static void record(u32 op, u32 reg, u32 value, u32 mask)
{
	struct event event = { op, reg, value, mask };
	if (f.trial >= WDMA_OOM || f.custom) {
		pos++;
		return;
	}
	assert(pos < ARRAY_SIZE(expected));
	if (f.compare && (pos >= count || memcmp(&expected[pos], &event, sizeof(event)))) {
		const struct event *old = &expected[pos];
		fprintf(stderr, "v%u variant %u trial %u event %zu: C %c %x %x %x, Rust %c %x %x %x\n",
			f.version, f.variant, f.trial, pos, old->op, old->reg, old->value, old->mask,
			op, reg, value, mask);
		abort();
	}
	expected[pos++] = event;
}

u32 wed_linux_read(Device *d, u32 reg)
{
	u32 val = 0;
	switch (reg) {
	case MTK_WED_EXT_INT_STATUS: val = f.irq_status; break;
	case MTK_WED_INT_STATUS: val = ~f.irq_status; break;
	case MTK_WED_RESET:
		if (f.trial == ROUTE_STUCK || (f.trial == SLOW && ++f.busy < 4))
			val = MTK_WED_RESET_RX_ROUTE_QM;
		break;
	case MTK_WED_ADDR_ELEM_TBL_CFG:
	case MTK_WED_PN_CHECK_CFG:
		if (f.trial != TABLE_STUCK &&
		    (f.trial != TABLE_LAST || ++f.table % 101 == 0) &&
		    (f.trial != TABLE_DELAY || ++f.table % 60 == 0))
			val = BIT(29);
		break;
	case MTK_WED_RRO_MSDU_PG_CTRL0(1) + MTK_WED_RING_OFS_COUNT: val = 313; break;
	}
	record('R', reg, val, 0);
	return val;
}

void wed_linux_write(Device *d, u32 reg, u32 val)
{
	if (reg == MTK_WED_RX_BM_INIT_PTR)
		f.bm_tail = val & MTK_WED_RX_BM_SW_TAIL;
	if (reg == MTK_WED_ADDR_ELEM_TBL_CFG)
		f.address_writes++;
	if (reg == MTK_WED_PN_CHECK_CFG)
		f.session_writes++;
	record('W', reg, val, 0);
}
void wed_linux_update(Device *d, u32 reg, u32 mask, u32 val)
{
	if (reg == MTK_WED_GLO_CFG && (val & MTK_WED_GLO_CFG_TX_DMA_EN))
		f.enables++;
	record('U', reg, val, mask | val);
}
void wed_linux_wdma_write(Device *d, u32 reg, u32 val) { record('D', reg, val, 0); }
u32 wed_linux_wdma_read(Device *d, u32 reg)
{
	record('d', reg, 0, 0);
	return 0xa5020380;
}
/* Compare user-visible text and ordering, independent of the printk prefix. */
static void diagnostic(const char *format, ...)
{
	char message[128];
	va_list args;
	va_start(args, format);
	int n = vsnprintf(message, sizeof(message), format, args);
	va_end(args);
	assert(n > 0 && n < sizeof(message) && message[n - 1] == '\n');
	for (int i = 0; i < n; i++)
		record('!', i, message[i], 0);
}
void wed_linux_warn(Device *d, const char *msg) { diagnostic("%s\n", msg); }
void wed_linux_wifi_write(Device *d, u32 reg, u32 val) { record('F', reg, val, 0); f.posts++; }
u32 wed_linux_wifi_read(Device *d, u32 reg) { record('f', reg, 0, 0); return 0xa58a; }
void wed_linux_mirror_write(Device *d, u32 reg, u32 val) { record('M', reg, val, 0); }
void wed_linux_sleep_us(Device *d, u32 min, u32 max) { record('T', min, max, 0); f.now += min; }
u64 wed_linux_time_us(Device *d) { return f.now; }
u32 wed_linux_rx_ring_size(Device *d) { return f.ring_size; }
u32 wed_linux_version(Device *d) { return d->version; }
u32 wed_linux_index(Device *d) { return d->hw->index; }
bool wed_linux_rx_capable(Device *d) { return mtk_wed_get_rx_capa(d); }
bool wed_linux_hw_rro(Device *d) { return d->wlan.hw_rro; }
bool wed_linux_pcie(Device *d) { return d->wlan.bus_type == MTK_WED_BUS_PCIE; }
u32 wed_linux_flows(Device *d) { return d->hw->num_flows; }
bool wed_linux_init_done(Device *d) { return d->init_done; }
void wed_linux_set_init_done(Device *d, bool enabled) { d->init_done = enabled; }
void wed_linux_set_running(Device *d, bool enabled) { d->running = enabled; }
void mock_deinit(Device *d) { record('X', 0, 0, 0); }
bool mock_reset(Device *d, u32 mask)
{
	if (mask == MTK_WED_RESET_TX_BM)
		f.tx_resets++;
	record('Z', mask, 0, 0);
	return !((mask == MTK_WED_RESET_WED && f.trial == RESET_STUCK) ||
		 (mask == MTK_WED_RESET_TX_BM && f.trial == TX_BM_STUCK));
}
bool mock_poll_busy(Device *d, u32 reg, u32 mask)
{
	record('B', reg, 0, mask);
	return (f.trial == NO_STA && reg == MTK_WED_AMSDU_STA_INFO) ||
	       (f.trial == NO_QMEM && reg == MTK_WED_MON_AMSDU_QMEM_STS1);
}
int mock_rx_buffer_alloc(Device *d)
{
	record('A', d->wlan.rx_npkt, 0, 0);
	return f.trial == NO_RX ? -ENOMEM : 0;
}
static int mtk_wed_wdma_rx_ring_setup(Device *d, u32 idx, u32 size, bool reset)
{
	record('L', idx, size, reset);
	return f.trial == WDMA_OOM ? -ENOMEM : 0;
}
#ifdef MTK_WDMA_GLO_CFG_RESV_BUFF
static int mtk_wed_wdma_tx_ring_setup(Device *d, u32 idx, u32 size, bool reset)
{
	record('K', idx, size, reset);
	return 0;
}
#endif
int mock_ensure_wdma_rx(Device *d)
{
	for (unsigned i = 0; i < ARRAY_SIZE(d->rx_wdma); i++)
		if (!d->rx_wdma[i].desc && mtk_wed_wdma_rx_ring_setup(d, i, 16, false))
			return -ENOMEM;
#ifdef MTK_WDMA_GLO_CFG_RESV_BUFF
	if (mtk_wed_is_v2(d->hw) && !d->rx_ring[0].desc)
		return mtk_wed_wdma_tx_ring_setup(d, 0, MTK_WED_WDMA_RING_SIZE, !!d->tx_wdma[0].desc);
#endif
	return 0;
}
static int mtk_wed_mcu_send_msg(struct mtk_wed_wo *wo, u32 id, u32 cmd,
				const void *data, size_t len, bool wait)
{
	const u8 *bytes = data;
	assert(len == 32);
	record('O', cmd, id, wait);
	for (size_t i = 0; i < len; ++i)
		record('o', i, bytes[i], 0);
	return f.trial == NO_WO ? -ETIMEDOUT : 0;
}
int wed_linux_send(Device *d, u32 cmd, const void *data, int len, bool wait)
{
	return mtk_wed_mcu_send_msg(NULL, 1, cmd, data, len, wait);
}

static u32 readl(const void *ptr)
{
	uintptr_t byte = (uintptr_t)ptr - (uintptr_t)f.windows;
	assert(byte < sizeof(f.windows) && byte % 4 == 0);
	u32 value = *(const u32 *)ptr;
	if (byte % 16 == MTK_WED_RING_OFS_CPU_IDX &&
	    (f.trial == STUCK_FILL || (f.trial == SLOW && ++f.heads % 3)))
		value = 0;
	if (byte % 16 == MTK_WED_RING_OFS_CPU_IDX && f.trial == STALE_HEAD)
		value = MTK_WED_RX_RING_SIZE - 1;
	record('P', byte, value, 0);
	return value;
}
static struct regmap *syscon_regmap_lookup_by_phandle(struct device_node *node, const char *name)
{
	static struct regmap map;
	assert(!strcmp(name, "mediatek,wed-pcie"));
	record('p', 0, 0, 0);
	return f.trial == NO_PCIE ? NULL : &map;
}
#define IS_ERR(regs) (!(regs))
#define regmap_update_bits(map, reg, mask, val) record('b', reg, val, mask)
static int regmap_write(struct regmap *map, u32 reg, u32 value)
{
	if (map) {
		wed_linux_mirror_write(NULL, reg, value);
		return 0;
	}
	assert(reg == MTK_WED_RESET && value == MTK_WED_RESET_RX_ROUTE_QM);
	if (f.trial == ROUTE_WRITE_ERR)
		return -EIO;
	wed_linux_write(NULL, reg, value);
	return 0;
}
static int regmap_read(struct regmap *map, u32 reg, u32 *result)
{
	assert(!map && reg == MTK_WED_RESET);
	if (f.trial == ROUTE_READ_ERR)
		return -EIO;
	*result = wed_linux_read(NULL, reg);
	return 0;
}
#define net_ratelimit() 1
#define pr_err(fmt, idx, status) record('E', idx, status, 0)
#define pr_info(...) diagnostic(__VA_ARGS__)
#define dev_err(device, ...) ((void)(device), diagnostic(__VA_ARGS__))
#define wed_r32 wed_linux_read
#define wed_w32 wed_linux_write
#define wed_m32 wed_linux_update
#define wed_set(d, r, m) wed_linux_update(d, r, 0, m)
#define wed_clr(d, r, m) wed_linux_update(d, r, m, 0)
#define wdma_r32 wed_linux_wdma_read
#define wdma_w32 wed_linux_wdma_write
#define wifi_r32 wed_linux_wifi_read
#define wifi_w32 wed_linux_wifi_write
#define usleep_range(a, b) wed_linux_sleep_us(NULL, a, b)
#define mtk_wed_deinit mock_deinit
#define mtk_wed_reset mock_reset
#define mtk_wed_poll_busy mock_poll_busy
#define mtk_wed_rx_buffer_alloc mock_rx_buffer_alloc
#include "bridge.h"
struct pci_dev { int bus; };
#define pci_domain_nr(bus) (bus)
static struct mtk_wed_hw *hw_list[3];
#include "reference.h"
#include "../../bridge.h"

static void assignment(void)
{
	struct mtk_wed_hw hw[3] = {};
	struct pci_dev pci = {};
	Device d = { .wlan.pci_dev = &pci }, busy = {};
	struct wed_slots slots = {};
	int cases = 0;

	/* Each slot is absent, or v1/v2/v3 and independently free or busy. */
	for (int domain = -1; domain <= 1; domain++) {
		pci.bus = domain;
		d.wlan.bus_type = domain < 0 ? MTK_WED_BUS_AXI : MTK_WED_BUS_PCIE;
		for (int state = 0; state < 343; state++) {
			int value = state;

			slots.unavailable = 0;
			for (int i = 0; i < 3; i++, value /= 7) {
				int v = value % 7;

				hw_list[i] = v ? &hw[i] : NULL;
				slots.version[i] = hw[i].version = (v + 1) / 2;
				hw[i].wed_dev = v && !(v & 1) ? &busy : NULL;
				if (hw[i].wed_dev)
					slots.unavailable |= BIT(i);
			}
			struct mtk_wed_hw *selected = mtk_wed_assign(&d);
			int id = wed_rs_assign(slots, domain, 0);

			assert(id == (selected ? 4 + (selected - hw) : -ENODEV));
			if (selected) {
				u32 last = INT32_MAX >> 2;

				assert(wed_rs_assign(slots, domain, last - 1) == (last << 2 | (id & 3)));
				assert(wed_rs_assign(slots, domain, last) == -EOVERFLOW);
			}
			cases++;
		}
	}
	slots = (struct wed_slots){ .version = {2, 2, 2} };
	assert(wed_rs_assign(slots, 2, 0) == -ENODEV);
	assert(wed_rs_assign(slots, -2, 0) == -ENODEV);
	printf("WED slot assignment: %d C differential cases\n", cases);
}

extern int rust_hw(Device *d, u32 op, u32 arg, void *regs);

static int invoke(Device *d, u32 op, u32 arg, void *regs)
{
	if (f.compare)
		return rust_hw(d, op, arg, regs);
	switch (op) {
	case 0: mtk_wed_hw_init_early(d); break;
	case 1: mtk_wed_start(d, arg); break;
	case 2: mtk_wed_irq_set_mask(d, arg); break;
	case 3: return mtk_wed_irq_get(d, arg);
	case 4: mtk_wed_start_hw_rro(d, arg, false); break;
	case 5: mtk_wed_start_hw_rro(d, arg, true); break;
	case 6: mtk_wed_rro_rx_ring_setup(d, arg, regs); break;
	case 7: mtk_wed_msdu_pg_rx_ring_setup(d, arg, regs); break;
	case 8: return mtk_wed_ind_rx_ring_setup(d, regs);
	default: abort();
	}
	return 0;
}

static void exercise(u32 v, u32 mode, enum trial trial, bool rust, u32 capacity, u32 npkt)
{
	static const struct mtk_wed_soc_data *const soc[] = { NULL, &mt7622_data, &mt7986_data, &mt7988_data };
	static struct mtk_wdma_desc wdma;
	static struct regmap mirror;
	struct mtk_wed_amsdu pages[MTK_WED_AMSDU_NPAGES] = {};
	struct device platform = {};
	struct mtk_eth eth = { .dev = &platform };
	struct mtk_wed_hw hw = {
		.soc = soc[v], .eth = &eth, .dev = &platform, .index = mode % (v == 3 ? 3 : 2),
		.version = v, .num_flows = (mode & 1), .pcie_base = 0x18000000, .wdma_phy = 0x18002340,
		.wed_amsdu = v == 3 ? pages : NULL, .mirror = &mirror,
	};
	Device d = {
		.hw = &hw, .version = v, .wdma_idx = hw.index,
		.wlan = {
			.id = (mode & 4) ? 0x7992 : 0x7996, .msi = mode & 1,
			.bus_type = v == 2 && (mode & 2) ? MTK_WED_BUS_AXI : MTK_WED_BUS_PCIE,
			.hw_rro = (v == 3 && (mode & 2)), .wcid_512 = mode & 4,
			.phy_base = 0x18000000, .wpdma_phys = 0x18200000, .wpdma_int = 0x18201000,
			.wpdma_mask = 0x18201004, .wpdma_tx = 0x18201400, .wpdma_txfree = 0x18201800,
			.wpdma_rx_glo = 0x18201900, .wpdma_rx = { 0x18201c00, 0x18201c10 },
			.wpdma_rx_rro = { 0x18201e00, 0x18201e10 }, .wpdma_rx_pg = 0x18201f00,
			.token_start = v == 3 ? 8192 : 4096, .nbuf = v == 3 ? 8192 : 4096,
			.rx_npkt = v == 3 ? ((mode & 1) ? 32768 : 24576) : npkt,
			.rx_nbuf = 65536, .rx_size = 1728, .amsdu_max_len = 1536,
			.amsdu_max_subframes = 8, .tx_tbit = { 30, 31 },
			.txfree_tbit = v == 3 && !(mode & 4) && (mode & 2) ? 17 : 2,
			.rx_tbit = { v == 3 ? 12 : 22, v == 3 ? 13 : 23 },
			.rro_rx_tbit = { 16, mode & 4 ? 17 : 14 }, .rx_pg_tbit = { 18, 19, 23 },
			.ind_cmd = { .se_group_nums = 128, .win_size = 5,
				.particular_sid = (mode & 4) ? 1 : 1024,
				.ack_sn_addr = 0x2310, .particular_se_phys = 0x81234000,
				.addr_elem_phys = { 0x102030400ULL, 0x12340800, 0x12340c00 } },
		},
		.tx_buf_ring = { .size = v == 3 ? 65536 : 4096, .desc_phys = 0x41400000 },
		.rx_buf_ring.desc_phys = 0x41000000, .hw_rro.desc_phys = 0x42000000,
		.rro = { .miod_phys = 0x15198000, .fdbk_phys = 0x15198800, .ring.desc_phys = 0x43000000 },
	};
	pos = 0;
	f = (typeof(f)){
		.trial = trial, .compare = rust, .version = v, .variant = mode,
		.ring_size = capacity, .custom = capacity != MTK_WED_RX_RING_SIZE || npkt != 12288,
	};
	for (u32 i = 0; i < ARRAY_SIZE(pages); i++)
		pages[i].txd_phy = 0x50000000 + i * 0x10000;
	for (u32 i = 0; i < ARRAY_SIZE(f.windows); i++) {
		f.windows[i][0] = 0x43001008 + i * 0x8000;
		f.windows[i][1] = capacity;
		f.windows[i][2] = capacity - 1;
	}
	d.rx_wdma[0].desc = (mode & 4) ? &wdma : NULL;
	for (u32 i = 0; i < 2; i++) {
		d.rx_ring[i].flags = i == 0 || (mode & 1) ? MTK_WED_RING_CONFIGURED : 0;
		d.rx_ring[i].wpdma = f.windows[i];
	}
	int err = invoke(&d, 0, 0, NULL);
	if (trial == RESET_STUCK) {
		assert(err == -ETIMEDOUT && !d.init_done && !d.running && f.enables == 0);
		return;
	}
	assert(!err);
	if (trial == INVALID_WINDOWS) {
		size_t before = pos;
		assert(!invoke(&d, 6, UINT32_MAX, f.windows[2]));
		assert(!invoke(&d, 6, 0, NULL));
		assert(!invoke(&d, 7, 3, f.windows[4]));
		assert(!invoke(&d, 7, 0, NULL));
		assert(invoke(&d, 8, 0, NULL) == -EINVAL);
		assert(pos == before && !d.rx_rro_ring[0].wpdma &&
		       !d.rx_page_ring[0].wpdma && !d.ind_cmd_ring.wpdma);
		return;
	}
	if (d.wlan.hw_rro) {
		for (u32 i = 0; i < 2; i++)
			invoke(&d, 6, i, f.windows[2 + i]);
		for (u32 i = 0; i < 3; i++)
			invoke(&d, 7, i, f.windows[4 + i]);
		assert(!invoke(&d, 8, 0, f.windows[7]));
		assert(f.address_writes == d.wlan.ind_cmd.se_group_nums);
		assert(f.session_writes == d.wlan.ind_cmd.particular_sid);
	}
	err = invoke(&d, 1, 0xa55a0012, NULL);
	if (trial >= WDMA_OOM && trial <= ROUTE_READ_ERR) {
		assert(err == (trial == WDMA_OOM ? -ENOMEM : trial >= ROUTE_WRITE_ERR ? -EIO : -ETIMEDOUT));
		assert(!d.init_done && !d.running && f.enables == 0);
		if (trial == ROUTE_STUCK)
			assert(f.now == 1500000);
		return;
	}
	if (rust && wed_linux_rx_capable(&d))
		assert(err == (trial == NO_WO ? -ETIMEDOUT : trial == NO_RX ? -ENOMEM : 0));
	if (f.custom) {
		assert(trial == OK || trial == SLOW || trial == STALE_HEAD);
		assert(f.bm_tail == npkt && d.init_done && d.running);
		assert(f.posts == (trial == STALE_HEAD ? 0 : 2));
		return;
	}
	if (trial == RESTART) {
		d.running = false;
		assert(!invoke(&d, 1, 0xa55a0012, NULL));
		assert(f.tx_resets == 1 && f.enables == 2);
	}
	record('I', d.init_done, d.running, f.posts);
	if (d.running) {
		invoke(&d, 4, 0x00008888, NULL);
		invoke(&d, 5, 0x00808888, NULL);
	}
	for (u32 bit = 0; bit <= 33; bit++) {
		f.irq_status = bit < 32 ? (u32)BIT(bit) : bit == 32 ? UINT32_MAX : 0;
		f.irq_mask = bit == 33 ? UINT32_MAX : bit % 2 ? 0x55aa33cc : 0;
		invoke(&d, 2, f.irq_mask, NULL);
		u32 irq = invoke(&d, 3, f.irq_mask, NULL);
		assert(irq == (~f.irq_status & f.irq_mask));
	}
	if (rust) {
		assert(pos == count);
		total += pos;
		cases++;
	} else {
		count = pos;
	}
}

int main(void)
{
	assignment();
	for (u32 version = 1; version <= 3; version++)
		for (u32 variant = 0; variant < 8; variant++)
			for (enum trial trial = OK; trial <= RESTART; trial++) {
				exercise(version, variant, trial, false, MTK_WED_RX_RING_SIZE, 12288);
				exercise(version, variant, trial, true, MTK_WED_RX_RING_SIZE, 12288);
			}
	for (enum trial trial = WDMA_OOM; trial <= ROUTE_READ_ERR; trial++)
		exercise(2, 6, trial, true, MTK_WED_RX_RING_SIZE, 12288);
	exercise(3, 2, INVALID_WINDOWS, true, MTK_WED_RX_RING_SIZE, 12288);
	unsigned reduced = 0;
	for (u32 ring = 512; ring <= MTK_WED_RX_RING_SIZE; ring += 512) {
		for (u32 npkt = 4096; npkt <= 12288; npkt += 4096) {
			if (ring == MTK_WED_RX_RING_SIZE && npkt == 12288)
				continue;
			exercise(2, 7, OK, true, ring, npkt);
			exercise(2, 7, SLOW, true, ring, npkt);
			reduced += 2;
			if (ring != MTK_WED_RX_RING_SIZE) {
				exercise(2, 7, STALE_HEAD, true, ring, npkt);
				reduced++;
			}
		}
	}
	printf("WED HW: %zu differential cases, %zu events, 7 failure-boundary and %u reduced-capacity cases\n",
	       cases, total, reduced);
	return 0;
}
