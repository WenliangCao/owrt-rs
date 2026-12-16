// SPDX-License-Identifier: GPL-2.0-only
#include "ppe_rs/hw/bridge.c"
#include "original.inc"

struct fixture { struct mtk_eth eth; struct device device; struct bus bus; };
static struct fixture c, rs;
static unsigned traces, reads, mtus;
static u32 seed = 0x7981cafe;
static u32 next(void)
{
	seed ^= seed << 13;
	seed ^= seed >> 17;
	seed ^= seed << 5;
	return seed;
}
static void use(struct fixture *f)
{
	bus = &f->bus;
	dev = &f->device;
	bus->used = 0;
}
static void setup(struct fixture *f, const struct mtk_soc_data *soc)
{
	*f = (struct fixture){};
	f->eth.soc = soc;
	f->eth.dev = &f->device;
	f->device.foe = 0x46800000;
	f->device.mib = 0x58000000;
	use(f);
}
static void finish(unsigned retained)
{
	assert(!dev->live_hash && !dev->live_debug && !held);
	for (unsigned i = 0; i < dev->count; i++) {
		struct allocation *a = &dev->memory[i];
		if (!a->ptr)
			continue;
		if (!a->managed) {
			assert(retained && a->dma);
			retained--;
		}
		free(a->ptr);
	}
	assert(!retained);
}
static void compare(void)
{
	assert(c.bus.used == rs.bus.used);
	assert(!memcmp(c.bus.events, rs.bus.events, c.bus.used * sizeof(struct event)));
	assert(!memcmp(c.bus.regs, rs.bus.regs, sizeof(c.bus.regs)));
	traces++;
}
static void compare_mib(struct mtk_ppe *a, struct mtk_ppe *b, u16 slot)
{
	for (int i = 0; i < 4; i++) {
		unsigned reg = MTK_PPE_MIB_SER_R0 / 4 + i;
		c.bus.regs[reg] = rs.bus.regs[reg] = next();
	}
	use(&c);
	spin_lock_bh(&a->flow_lock);
	struct mtk_foe_accounting *left = original_mtk_ppe_mib_entry_read(a, slot);
	spin_unlock_bh(&a->flow_lock);
	use(&rs);
	spin_lock_bh(&b->flow_lock);
	struct mtk_foe_accounting *right = mtk_ppe_mib_entry_read(b, slot);
	assert(right == ppe_rs_acct_data(b, slot));
	assert(!!left == !!right);
	if (left)
		assert(left->packets == right->packets && left->bytes == right->bytes);
	spin_unlock_bh(&b->flow_lock);
	compare();
	reads++;
}
static void differential(const struct mtk_soc_data *soc, bool mt7621)
{
	CONFIG_SOC_MT7621 = mt7621;
	setup(&c, soc);
	struct mtk_ppe *a = c.eth.ppe[0] = original_mtk_ppe_init(&c.eth, bus->regs, 0);
	setup(&rs, soc);
	struct mtk_ppe *b = rs.eth.ppe[0] = mtk_ppe_init(&rs.eth, bus->regs, 0);
	assert(a && b && a->version == b->version && a->accounting == b->accounting);
	assert(c.device.count == rs.device.count);
	for (unsigned i = 1; i < c.device.count; i++)
		assert(c.device.memory[i].size == rs.device.memory[i].size);
	for (unsigned i = 0; i < ARRAY_SIZE(c.bus.regs); i++)
		c.bus.regs[i] = rs.bus.regs[i] = next();
	size_t bytes = MTK_PPE_ENTRIES * soc->foe_entry_size;
	memset(a->foe_table, 0x5a, bytes);
	memset(b->foe_table, 0x5a, bytes);
	use(&c);
	original_mtk_ppe_start(a);
	use(&rs);
	assert(!ppe_hw_ready(&rs.eth));
	mtk_ppe_start(b);
	assert(b->running && !memcmp(a->foe_table, b->foe_table, bytes));
	compare();
	for (int mtu = 0; mtu < 16384; mtu++) {
		use(&c);
		original_mtk_ppe_update_mtu(a, mtu);
		use(&rs);
		mtk_ppe_update_mtu(b, mtu);
		compare();
		mtus++;
	}
	if (b->accounting) {
		memset(a->acct_table, 0xff, MTK_PPE_ENTRIES * 16);
		memset(b->acct_table, 0xff, MTK_PPE_ENTRIES * 16);
	}
	for (int i = 0; i < 2 * MTK_PPE_ENTRIES; i++)
		compare_mib(a, b, i & MTK_PPE_HASH_MASK);
	use(&c);
	mtk_ppe_cache_clear(a);
	use(&rs);
	spin_lock_bh(&b->flow_lock);
	ppe_rs_cache_clear(b);
	assert(!ppe_rs_acct_data(b, 0xffff) && !mtk_ppe_mib_entry_read(b, MTK_PPE_ENTRIES));
	spin_unlock_bh(&b->flow_lock);
	compare();
	if (b->accounting) {
		c.bus.timeout = rs.bus.timeout = true;
		compare_mib(a, b, 77);
		use(&rs);
		spin_lock_bh(&b->flow_lock);
		assert(mtk_ppe_mib_entry_read(b, 11));
		assert(bus->used == 1 && bus->events[0].op == READ);
		bus->timeout = false;
		bus->regs[MTK_PPE_MIB_SER_CR / 4] = 0;
		assert(mtk_ppe_mib_entry_read(b, 12));
		assert(bus->events[2].op == WRITE && bus->events[3].op == ATOMIC);
		spin_unlock_bh(&b->flow_lock);
		c.bus.regs[MTK_PPE_MIB_SER_CR / 4] = rs.bus.regs[MTK_PPE_MIB_SER_CR / 4];
	}
	for (int timeout = 1; timeout >= 0; timeout--) {
		c.bus.timeout = rs.bus.timeout = timeout;
		use(&c);
		int err = original_mtk_ppe_prepare_reset(a);
		use(&rs);
		assert(mtk_ppe_prepare_reset(b) == err && !b->running);
		compare();
	}
	memset(a->foe_table, 0xcc, bytes);
	memset(b->foe_table, 0xcc, bytes);
	for (int timeout = 1; timeout >= 0; timeout--) {
		c.bus.timeout = rs.bus.timeout = timeout;
		use(&c);
		int err = original_mtk_ppe_stop(a);
		use(&rs);
		assert((timeout ? mtk_ppe_stop(b) : ppe_hw_ready(&rs.eth)) == err);
		assert(!b->running && ppe_hw_active(b) == !!timeout);
		assert(!memcmp(a->foe_table, b->foe_table, bytes));
		compare();
	}
	use(&c);
	original_mtk_ppe_deinit(&c.eth);
	assert(dev->live_debug == 1); /* no removal hook on the original path */
	dev->live_debug = 0;
	finish(0);
	use(&rs);
	mtk_ppe_deinit(&rs.eth);
	mtk_ppe_deinit(&rs.eth);
	assert(!rs.eth.ppe[0] && bus->used == 0);
	finish(0);
}

static void failures(void)
{
	struct mtk_soc_data soc = {96, 2, 4, 2, true};
	for (int fail = 1; fail <= 6; fail++) {
		setup(&rs, &soc);
		dev->fail_at = fail;
		assert(!mtk_ppe_init(&rs.eth, bus->regs, 0));
		assert(dev->attempt == fail && !bus->used);
		finish(0);
	}
	for (int type = 0; type < 4; type++) {
		struct mtk_soc_data bad = soc;
		setup(&rs, &bad);
		switch (type) {
		case 0: bad.hash_offset = 0; break;
		case 1: bad.foe_entry_size = 80; break;
		case 2: dev->foe = 0xfff00000; break;
		case 3: dev->mib = 1ULL << 32; break;
		}
		assert(!mtk_ppe_init(&rs.eth, bus->regs, 0));
		finish(0);
	}
	setup(&rs, &soc);
	assert(!mtk_ppe_init(&rs.eth, bus->regs, -1));
	assert(!mtk_ppe_init(&rs.eth, bus->regs, 3));
	mtk_ppe_start(NULL);
	mtk_ppe_update_mtu(NULL, 1500);
	assert(!mtk_ppe_stop(NULL) && mtk_ppe_prepare_reset(NULL) == -EINVAL);
	assert(!bus->used);
	/* Hole at slot 1. Deinit must still find slot 2. */
	for (int i = 0; i < 3; i += 2) {
		rs.eth.ppe[i] = mtk_ppe_init(&rs.eth, bus->regs, i);
		assert(rs.eth.ppe[i]);
	}
	struct mtk_ppe *ppe = rs.eth.ppe[2];
	mtk_ppe_start(ppe);
	bus->timeout = true;
	assert(mtk_ppe_stop(ppe) == -ETIMEDOUT);
	use(&rs);
	mtk_ppe_start(ppe);
	assert(!bus->used && !ppe->running);
	assert(ppe_hw_ready(&rs.eth) == -ETIMEDOUT);
	use(&rs);
	mtk_ppe_deinit(&rs.eth);
	assert(!rs.eth.ppe[0] && !rs.eth.ppe[2]);
	finish(2);
	/* A stuck serial port can outlive a successful PPE idle poll. */
	setup(&rs, &soc);
	ppe = rs.eth.ppe[0] = mtk_ppe_init(&rs.eth, bus->regs, 0);
	assert(ppe);
	mtk_ppe_start(ppe);
	bus->mib_timeout = true;
	spin_lock_bh(&ppe->flow_lock);
	assert(mtk_ppe_mib_entry_read(ppe, 2));
	spin_unlock_bh(&ppe->flow_lock);
	assert(mtk_ppe_stop(ppe) == -ETIMEDOUT);
	assert(ppe_hw_active(ppe) && !ppe->running);
	assert(bus->events[bus->used - 2].op == POLL);
	assert(bus->events[bus->used - 2].off == MTK_PPE_MIB_SER_CR);
	use(&rs);
	bus->mib_timeout = false;
	assert(!ppe_hw_ready(&rs.eth));
	assert(!ppe_hw_active(ppe));
	mtk_ppe_deinit(&rs.eth);
	finish(0);
}
int main(void)
{
	differential(&(struct mtk_soc_data){80, 1, 2, 1, false}, true);
	differential(&(struct mtk_soc_data){80, 1, 2, 2, true}, false);
	differential(&(struct mtk_soc_data){96, 2, 4, 2, true}, false);
	differential(&(struct mtk_soc_data){128, 3, 4, 2, true}, false);
	failures();
	printf("PASS %u traces, %u MIB, %u MTU, 6 allocation failures, stop retry and DMA quarantine\n",
	       traces, reads, mtus);
}
