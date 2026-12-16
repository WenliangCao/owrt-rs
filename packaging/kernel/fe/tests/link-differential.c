// SPDX-License-Identifier: GPL-2.0-only
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef uint32_t u32;
typedef uint16_t u16;
#define BIT(n) (1u << (n))
#define GENMASK(h,l) ((UINT32_MAX >> (31-(h))) & (UINT32_MAX << (l)))
#define FIELD_PREP(mask,x) (((u32)(x) << __builtin_ctz(mask)) & (mask))
#define DIV_ROUND_UP(n,d) (((n)+(d)-1)/(d))
#define min_t(t,a,b) ((t)(a) < (t)(b) ? (t)(a) : (t)(b))
#define MTK_QDMA 1
#define MT7988_CAPS 33
#define MTK_HAS_CAPS(caps, bit) ((caps) & (bit))
#define SPEED_10 10
#define SPEED_100 100
#define SPEED_1000 1000
#define CONFIG_SOC_MT7621 0
#define IS_ENABLED(config) (controller.profile & 2)
#define HZ 5
#define time_after(a,b) ((long)((b)-(a)) < 0)
#define dev_err(...) do {} while (0)
#define mtk_is_netsys_v1(e) ((e)->profile & 4)
#define mtk_is_netsys_v3_or_greater(e) ((e)->profile & 8)

struct mtk_reg_map { struct { u32 qtx_sch; } qdma; };
struct mtk_soc_data { u32 caps; const struct mtk_reg_map *reg_map; };
struct mtk_eth { u32 profile; const struct mtk_soc_data *soc; u32 mdc_divider; };
struct mii_bus { void *priv; };
struct trace {
	u32 writes[2], registers[2], count, reads, yields;
};
static struct trace trace;
static struct mtk_reg_map reg_map = { { 0x3210 } };
static struct mtk_soc_data soc = { 0, &reg_map };
static struct mtk_eth controller = { 0, &soc, 0 };
static struct mii_bus bus = { &controller };
static unsigned long jiffies;
static u32 blocked;

u32 mtk_r32(struct mtk_eth *eth, u32 reg)
{
	trace.reads++;
	/* Model busy before and for one poll after every command, and
	 * independently fail entry, address, or data phase when requested. */
	return trace.count == blocked || trace.count == jiffies + 1
		? BIT(31) : 0xdead;
}
void mtk_w32(struct mtk_eth *eth, u32 word, u32 reg)
{
	if (trace.count < 2) {
		trace.writes[trace.count] = word;
		trace.registers[trace.count] = reg;
	}
	trace.count++;
}
u32 mtk_m32(struct mtk_eth *eth, u32 mask, u32 set, u32 reg)
{
	mtk_w32(eth, (mtk_r32(eth, reg) & ~mask) | set, reg);
	return reg;
}
static void cond_resched(void)
{
	jiffies++;
	trace.yields++;
}
#include "extracted.h"

uint64_t fe_os_link_mdio_deadline(void) { return jiffies + HZ; }
bool fe_os_link_mdio_expired(uint64_t deadline) { return time_after(jiffies, deadline); }
void fe_os_link_resched(void) { cond_resched(); }
int fe_os_link_mdio_timeout(void *eth) { return -ETIMEDOUT; }
void *fe_os_link_mdio_eth(struct mii_bus *bus) { return bus->priv; }
u32 fe_os_link_qtx_profile(struct mtk_eth *eth) { return eth->profile; }
u32 fe_os_link_qtx_register(struct mtk_eth *eth, u32 idx)
{
	return eth->soc->reg_map->qdma.qtx_sch + MTK_QTX_OFFSET * idx;
}

void *start_case(u32 profile, u32 fail_phase)
{
	controller.profile = profile;
	soc.caps = (profile & 8) ? 1 : MT7988_CAPS;
	soc.caps = (soc.caps & ~1u) | (profile & 1);
	jiffies = 0;
	blocked = fail_phase;
	memset(&trace, 0, sizeof(trace));
	return &bus;
}
void read_trace(struct trace *dest) { *dest = trace; }

int stock_mdio(u32 kind, int addr, int devad, int reg, u16 val)
{
	switch (kind) {
	case 0: return mtk_mdio_read_c22(&bus, addr, reg);
	case 1: return mtk_mdio_write_c22(&bus, addr, reg, val);
	case 2: return mtk_mdio_read_c45(&bus, addr, devad, reg);
	case 3: return mtk_mdio_write_c45(&bus, addr, devad, reg, val);
	default: return -EINVAL;
	}
}
void stock_scheduler(u32 idx, int speed) { mtk_set_queue_speed(&controller, idx, speed); }

bool fe_os_link_is_v3(struct mtk_eth *eth) { return mtk_is_netsys_v3_or_greater(eth); }
u32 fe_os_link_mdio_divider(struct mtk_eth *eth) { return eth->mdc_divider; }
void use_divider(u32 divider) { controller.mdc_divider = divider; }
u32 stock_clock(u32 freq)
{
	if (freq > MDC_MAX_FREQ || freq < MDC_MAX_FREQ / MDC_MAX_DIVIDER)
		return 0;
	controller.mdc_divider = stock_divider(freq);
	mtk_mdio_config(&controller);
	return controller.mdc_divider;
}

static bool locked;
void fe_os_link_mdio_lock(void *eth)
{
	if (locked)
		__builtin_trap();
	locked = true;
}
void fe_os_link_mdio_unlock(void *eth)
{
	if (!locked)
		__builtin_trap();
	locked = false;
}
