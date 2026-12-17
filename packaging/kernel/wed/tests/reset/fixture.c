// SPDX-License-Identifier: GPL-2.0-only
/* Compile the unchanged reset paths extracted by run.py against a trace of
 * their MMIO and firmware boundary. No kernel structs cross this fixture. */
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef uint32_t u32, __le32;
typedef uint8_t u8;
#define __packed
#define __aligned(n)
#define __iomem
#define ARRAY_SIZE(a) (sizeof(a) / sizeof((a)[0]))
#define BIT(n) (1U << (n))
#define GENMASK(h, l) ((UINT32_MAX >> (31 - (h))) & (UINT32_MAX << (l)))
#define FIELD_GET(m, x) (((x) & (m)) >> __builtin_ctz(m))
#define CONFIG_NET_MEDIATEK_SOC_WED
#include "mtk_wed_regs.h"
#include "types.inc"

struct mtk_wed_hw {
	const struct mtk_wed_soc_data *soc;
	void *mirror, *wed_wo;
	int version, index;
};
struct mtk_wed_ring { int desc; };
struct mtk_wed_device {
	struct mtk_wed_hw *hw;
	struct mtk_wed_ring tx_ring[2], rx_ring[2], rx_wdma[2], tx_wdma[2];
	struct { bool hw_rro; } wlan;
	bool init_done;
	int version;
};
#include "soc.inc"

static uint64_t fail_poll;
static int fail_state, reads, fifo_at, polls;
static bool probing;
static u32 probe, address;
static char space;

static u32 read_reg(char bank, u32 reg)
{
	if (probing) {
		space = bank;
		address = reg;
		return probe;
	}
	printf("read %u\n", reg);
	if (reg == MTK_WED_WDMA_GLO_CFG) return 0x12345678;
	return ++reads == fifo_at ? 0x400000 : 0x1000000;
}
#define wed_r32(d, r) read_reg('w', r)
#define wdma_r32(d, r) read_reg('d', r)
#define wed_w32(d, r, v) printf("write %u %u\n", r, (u32)(v))
#define wdma_w32(d, r, v) printf("dwrite %u %u\n", r, (u32)(v))
#define wed_set(d, r, m) printf("set %u %u\n", r, (u32)(m))
#define wed_clr(d, r, m) printf("clear %u %u\n", r, (u32)(m))
#define wdma_clr(d, r, m) printf("dclear %u %u\n", r, (u32)(m))
#define regmap_write(m, r, v) printf("mirror %u %u\n", r, v)

/* Probe the actual C predicate with every individual bit toggled. This
 * recovers the tested mask even behind mtk_wed_check_busy(), without
 * copying any register constants or masks into expected traces. */
#define read_poll_timeout(op, val, cond, delay, timeout, before, args...) ({ \
	u32 tested = 0, wanted = 0;                                        \
	probing = true;                                                    \
	probe = 0; (val) = op(args);                                       \
	if (!(cond)) {                                                     \
		probe = wanted = 1; (val) = op(args);                      \
		if (!(cond)) abort();                                      \
	}                                                                  \
	for (int bit = 0; bit < 32; bit++) {                               \
		probe = wanted ^ BIT(bit); (val) = op(args);               \
		if (!(cond)) tested |= BIT(bit);                           \
	}                                                                  \
	probing = false;                                                   \
	printf("poll %c %u %u %u %u %u\n", space, address, tested, wanted, \
	       (u32)(delay), (u32)(timeout));                              \
	if (before || polls >= 64) abort();                                \
	(fail_poll & (1ULL << polls++)) ? -110 : 0;                       \
})
#define readx_poll_timeout(op, d, val, cond, delay, timeout) \
	read_poll_timeout(op, val, cond, delay, timeout, false, d)

#define mtk_wed_set_ext_int(d, v) printf("irq %d\n", v)
#define mtk_wed_set_512_support(d, v) printf("512 %d\n", v)
#define WARN_ON_ONCE(x) ((void)0)
#define dev_err(...) ((void)0)
#define ioremap(...) NULL
#define readl(...) 0U
#define writel(...) ((void)0)
#define iounmap(r) do { (void)(r); puts("stop_cpu"); } while (0)
#define mtk_wed_ring_reset(r, n, tx) puts((tx) ? "tx" : "rx")
#define mtk_wed_free_rx_buffer(d) puts("release")
#define mtk_wed_hwrro_free_buffer(d) do { if ((d)->wlan.hw_rro) puts("release_again"); } while (0)

static int mtk_wed_mcu_send_msg(void *wo, int module, int cmd, u8 *data,
			       int len, bool wait)
{
	if (len != 1 || module != 1) abort();
	printf("wo %d %u %d\n", cmd, *data, wait);
	return *data == fail_state ? -5 : 0;
}
#include "reset.inc"

int main(int argc, char **argv)
{
	if (argc != 8) return 1;
	int version = atoi(argv[2]), present = atoi(argv[4]);
	struct mtk_wed_hw hw = {
		.version = version, .index = 1,
		.soc = version == 1 ? &mt7622_data : version == 2 ? &mt7986_data : &mt7988_data,
	};
	struct mtk_wed_device dev = {
		.hw = &hw, .version = version, .wlan.hw_rro = atoi(argv[3]),
		.tx_ring[0].desc = 1, .rx_ring[0].desc = 1,
		.rx_wdma[0].desc = present & 1, .rx_wdma[1].desc = present & 2,
		.init_done = true,
	};
	fail_poll = strtoull(argv[5], NULL, 10);
	fail_state = atoi(argv[6]);
	fifo_at = atoi(argv[7]);
	switch (argv[1][0]) {
	case 's': mtk_wed_stop(&dev); break;
	case 'a': mtk_wdma_rx_reset(&dev); break;
	case 'd': mtk_wed_deinit(&dev); break;
	case 'r': mtk_wed_reset_dma(&dev); break;
	case 'w': mtk_wed_wo_reset(&dev); break;
	default: return 1;
	}
	printf("init %d\n", dev.init_done);
}
