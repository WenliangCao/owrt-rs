/* SPDX-License-Identifier: GPL-2.0-only */
/* Included twice, in independent translation units. No production test
 * hooks. Only the absent silicon, path discovery and WED leases are fake.
 * Keep real DMA allocation/devres, flow rules, skb parsing, software maps,
 * locks, statistics and both debugfs formatters. */
#include "lab.h"
#include "mtk_eth_soc.h"
#include "mtk_wed.h"
#include "mtk_ppe_regs.h"
#include <linux/vmalloc.h>
#include <linux/siphash.h>

static struct platform_device *pdev;
static struct mtk_eth hw;
static struct mtk_soc_data soc;
static struct dentry *root;
static bool cookies;

static int simulated_path(struct net_device *dev, const u8 *dst,
			  struct net_device_path_stack *st)
{
	struct net_device_path *p = &st->path[0];

	if (lab_state.wifi < 0)
		return -EOPNOTSUPP;
	st->num_paths = 1;
	p->type = DEV_PATH_MTK_WDMA;
	p->mtk_wdma.wdma_idx = lab_state.wifi;
	p->mtk_wdma.queue = lab_state.queue;
	p->mtk_wdma.bss = lab_state.bss;
	p->mtk_wdma.wcid = lab_state.wcid;
	p->mtk_wdma.amsdu = lab_state.amsdu;
	return 0;
}

static struct dsa_port *simulated_port(struct net_device *dev)
{
	static const struct dsa_device_ops ops = { .proto = DSA_TAG_PROTO_MTK };
	static struct dsa_port cpu = { .tag_ops = &ops };
	static struct dsa_port port = { .cpu_dp = &cpu };

	if (lab_state.dsa < 0)
		return ERR_PTR(-ENODEV);
	cpu.conduit = dev;
	port.index = lab_state.dsa;
	return &port;
}

static int lease(int i)
{
	if (i < 0 || i >= 3 || lab_state.fault == 1)
		return -ENODEV;
	lab_state.acquired[i]++;
#if PPE_WED_GENERATION_ID
	return lab_state.generation << 2 | i;
#else
	return 0;
#endif
}

static void unlease(int i)
{
#if PPE_WED_GENERATION_ID
	if ((unsigned int)i >> 2 != lab_state.generation) {
		lab_state.stale = i;
		return;
	}
	i &= 3;
#endif
	if (!WARN_ON(i < 0 || i >= 3))
		lab_state.acquired[i]--;
}

static struct registers *bank(void __iomem *where, u32 *offset)
{
	struct registers *r = &lab_state.regs[where >= (void *)lab_state.regs[2].words ? 2 :
				     where >= (void *)lab_state.regs[1].words];

	*offset = where - (void *)r->words;
	BUG_ON(*offset >= sizeof(r->words) || (*offset & 3));
	return r;
}

static u32 reg_read(void __iomem *where)
{
	u32 reg;
	struct registers *r = bank(where, &reg);

	if (reg == MTK_PPE_GLO_CFG && READ_ONCE(r->busy))
		return MTK_PPE_GLO_CFG_BUSY;
	return READ_ONCE(r->words[reg / 4]);
}

static void reg_write(u32 value, void __iomem *where)
{
	u32 reg;
	struct registers *r = bank(where, &reg);

	if (r->writes < ARRAY_SIZE(r->log)) {
		r->log[r->writes].offset = reg;
		/* DMA addresses are distinct by design; check width separately. */
		r->log[r->writes].data = (reg == MTK_PPE_TB_BASE ||
					 reg == MTK_PPE_MIB_TB_BASE) ? 0 : value;
	}
	r->writes++;
	if (reg == MTK_PPE_MIB_SER_CR) {
		r->reads++;
#if defined(OWRT_RUST_PPE) && !defined(PPE_SCREEN)
		/* Simulate the FE reusing a way during a serial wait. */
		if (lab_state.fault >= 3 && lab_state.fault <= 5) {
			u32 id = value & MTK_PPE_HASH_MASK;
			u32 *e = lab_state.foe[r - lab_state.regs] + soc.foe_entry_size * id;

			switch (lab_state.fault) {
			case 3: e[1] ^= 0x80000000; break;
			case 4: *e |= MTK_FOE_IB1_STATIC; break;
			case 5: *e = 0; break;
			}
			lab_state.fault = 0;
		}
#endif
		if (!r->hold) {
			memcpy(&r->words[MTK_PPE_MIB_SER_R0 / 4], r->values, sizeof(r->values));
			memset(r->values, 0, sizeof(r->values));
			value &= ~MTK_PPE_MIB_SER_CR_ST;
		}
	}
	WRITE_ONCE(r->words[reg / 4], value);
}

#ifdef OWRT_RUST_PPE
static size_t state_len;
static void *observe_state(size_t bytes)
{
	state_len = bytes;
	return vzalloc(bytes);
}

#ifndef PPE_SCREEN
static void *faultable_alloc(const void *src, size_t bytes, gfp_t flags)
{
	if (lab_state.fault == 2)
		return NULL;
	if (flags & __GFP_DIRECT_RECLAIM)
		lab_state.reclaim++;
	else
		lab_state.atomic++;
	return kmemdup(src, bytes, flags);
}
#endif
#endif

#define dev_fill_forward_path simulated_path
#define dsa_port_from_netdev simulated_port
#define mtk_wed_flow_add lease
#define mtk_wed_flow_remove unlease
#define mtk_r32(eth, reg) READ_ONCE(lab_state.now)
#define debugfs_create_dir(name, parent) debugfs_create_dir(name, root_directory())
static struct dentry *root_directory(void)
{
	return root;
}
#undef readl
#undef writel
#define readl reg_read
#define writel reg_write
#ifdef OWRT_RUST_PPE
#undef vzalloc
#define vzalloc(bytes) observe_state(bytes)
#ifdef PPE_SCREEN
#include "ppe_rs/bridge.c"
#else
#undef kmemdup
#define kmemdup(src, bytes, flags) faultable_alloc(src, bytes, flags)
#define ppe_os_lock count_lock
#define ppe_os_unlock unlock_real
#define ppe_os_load count_load
#include "ppe_rs/bridge.c"
#undef ppe_os_load
#undef ppe_os_lock
#undef ppe_os_unlock
void ppe_os_unlock(void *p);
void ppe_os_unlock(void *p)
{
	unlock_real(p);
	/* TC has dropped the engine lock, but still holds its own mutex.
	 * Run RX right here, without relying on a lucky preemption. */
	if (lab_state.pause_after && !--lab_state.pause_after)
		lab_state.between();
}

void *ppe_os_load(void *p, u32 child, u32 id);
void *ppe_os_load(void *p, u32 child, u32 id)
{
	lab_state.loads++;
	return count_load(p, child, id);
}

void *ppe_os_lock(void *p);
void *ppe_os_lock(void *p)
{
	void *state = count_lock(p);

	lab_state.locks++;
	return state;
}
#endif
#undef vzalloc
#include "ppe_rs/tc.c"
#include "ppe_rs/debug.c"
#undef kmemdup
#else
#include "mtk_ppe.c"
#ifdef PPE_RCU_ORACLE
/* The original TC path uses bare rhashtable_lookup() under a mutex.
 * Keep lockdep active: give just the lookup its required RCU read side
 * in the diagnostic oracle. The mutex still protects the returned entry.
 * Stock, SDK, profile and full-image oracles keep the original calls. */
#define rhashtable_lookup(t, key, params) rhashtable_lookup_fast(t, key, params)
#endif
#include "mtk_ppe_offload.c"
#ifdef PPE_RCU_ORACLE
#undef rhashtable_lookup
#endif
#include "mtk_ppe_debugfs.c"
#endif
#undef debugfs_create_dir

static void teardown(void)
{
	int i;

	mtk_ppe_deinit(&hw);
#ifndef OWRT_RUST_PPE
	if (cookies)
		rhashtable_destroy(&hw.flow_table);
#endif
	cookies = false;
	debugfs_remove_recursive(root);
	for (i = 0; i < ARRAY_SIZE(hw.netdev); i++)
		if (hw.netdev[i])
			free_netdev(hw.netdev[i]);
	platform_device_unregister(pdev);
}

static int probe(unsigned int version)
{
	int i, count = version;

	memset(&hw, 0, sizeof(hw));
	memset(&lab_state, 0, offsetof(struct lab, init));
	lab_state.generation = 0x123456;
	lab_state.dsa = -1;
	lab_state.wifi = -1;
	soc = (struct mtk_soc_data){
		.version = version, .offload_version = 2,
		.foe_entry_size = version == 1 ? 80 : version == 2 ? 96 : 128,
		.hash_offset = version == 1 ? 2 : 4, .has_accounting = true,
		.ppe_num = count,
	};
	pdev = platform_device_register_simple("ppe-lab-" LAB_NAME, PLATFORM_DEVID_NONE, NULL, 0);
	if (IS_ERR(pdev))
		return PTR_ERR(pdev);
	hw.dev = &pdev->dev;
	hw.soc = &soc;
	hw.dev->dma_mask = &hw.dev->coherent_dma_mask;
	if (dma_set_mask_and_coherent(hw.dev, DMA_BIT_MASK(32)))
		goto fail;
	root = debugfs_create_dir("ppe-lab-" LAB_NAME, NULL);
	if (IS_ERR_OR_NULL(root))
		goto fail;
	for (i = 0; i < ARRAY_SIZE(hw.netdev); i++) {
		struct mtk_mac *mac;

		hw.netdev[i] = alloc_etherdev(sizeof(*mac));
		if (!hw.netdev[i])
			goto fail;
		lab_state.dev[i] = hw.netdev[i];
		hw.netdev[i]->features |= NETIF_F_HW_TC;
		mac = netdev_priv(hw.netdev[i]);
		mac->hw = &hw;
		mac->ppe_idx = i % count;
	}
	for (i = 0; i < count; i++) {
		struct mtk_ppe *ppe;

		ppe = mtk_ppe_init(&hw, (void __iomem *)lab_state.regs[i].words, i);
		if (!ppe)
			goto fail;
		hw.ppe[i] = ppe;
		lab_state.foe[i] = ppe->foe_table;
		/* C has one eth-wide table. Avoid re-initializing (leaking)
		 * it in the multi-engine fixture. Rust handles both calls. */
#ifndef OWRT_RUST_PPE
		if (i)
			continue;
#endif
		if (mtk_eth_offload_init(&hw, i))
			goto fail;
		cookies = true;
	}
	return 0;
fail:
	teardown();
	return -ENOMEM;
}

static int lifecycle(int n, enum operation op, int mtu)
{
	struct mtk_ppe *ppe = hw.ppe[n];

	switch (op) {
	case START:
		mtk_ppe_start(ppe);
#ifdef OWRT_RUST_PPE
		if (!mtk_ppe_running(ppe))
			return -ETIMEDOUT;
#endif
		return 0;
	case STOP: return mtk_ppe_stop(ppe);
	case MTU: mtk_ppe_update_mtu(ppe, mtu); return 0;
	case RESET: return mtk_ppe_prepare_reset(ppe);
	}
	return -EINVAL;
}

static int flower(struct flow_cls_offload *f, int n)
{
	return mtk_flow_offload_cmd(&hw, f, n);
}

static int bind_block(void)
{
	struct flow_block block = {};
	struct flow_block_offload f = { .block = &block, .command = FLOW_BLOCK_BIND,
		.binder_type = FLOW_BLOCK_BINDER_TYPE_CLSACT_INGRESS };
	struct flow_block_cb *cb;
	int rc;

	INIT_LIST_HEAD(&block.cb_list);
	INIT_LIST_HEAD(&f.cb_list);
	rc = mtk_eth_setup_tc(hw.netdev[0], TC_SETUP_FT, &f);
	if (rc)
		return rc;
	list_splice_init(&f.cb_list, &block.cb_list);
	rc = mtk_eth_setup_tc(hw.netdev[0], TC_SETUP_BLOCK, &f);
	if (rc)
		return rc;
	f.command = FLOW_BLOCK_UNBIND;
	rc = mtk_eth_setup_tc(hw.netdev[0], TC_SETUP_FT, &f);
	if (rc || list_empty(&block.cb_list))
		return -EINVAL;
	rc = mtk_eth_setup_tc(hw.netdev[0], TC_SETUP_BLOCK, &f);
	if (rc || !list_empty(&block.cb_list) || list_empty(&f.cb_list))
		return -EINVAL;
	cb = list_first_entry(&f.cb_list, struct flow_block_cb, list);
	list_del(&cb->list);
	flow_block_cb_free(cb);
	return mtk_eth_setup_tc(hw.netdev[0], TC_SETUP_BLOCK, &f) == -ENOENT ? 0 : -EINVAL;
}

static void receive(int n, struct sk_buff *skb, u16 slot, u16 tick)
{
#ifdef OWRT_RUST_PPE
	owrt_ppe_rx(hw.ppe[n], skb, slot, tick, tick ? HZ / 10 : 0);
#else
	__mtk_ppe_check_skb(hw.ppe[n], skb, slot);
#endif
}

static void limited_rx(struct sk_buff *skb, u16 slot)
{
	mtk_ppe_check_skb(hw.ppe[0], skb, slot);
}

static int open_bind(struct inode *inode, struct file *file)
{
	inode->i_private = hw.ppe[0];
	file->f_inode = inode;
#ifdef OWRT_RUST_PPE
	file->f_op = &bind_fops;
#else
	file->f_op = &mtk_ppe_debugfs_foe_bind_fops;
#endif
	return file->f_op->open(inode, file);
}

static int dump(int n, struct seq_file *m, bool bound)
{
	m->private = hw.ppe[n];
#ifdef OWRT_RUST_PPE
	struct ppe_view view = { .ppe = hw.ppe[n], .bound = bound };
	loff_t pos = 0;
	void *cursor;

	m->private = &view;
	for (cursor = view_start(m, &pos); cursor; cursor = view_next(m, cursor, &pos)) {
		view_show(m, cursor);
		if (seq_has_overflowed(m))
			break;
	}
	view_stop(m, cursor);
	m->private = NULL;
	return 0;
#else
	return mtk_ppe_debugfs_foe_show(m, NULL, bound);
#endif
}

#ifndef OWRT_RUST_PPE
static unsigned int original_hash(void *entry)
{
	return mtk_ppe_hash_entry(&hw, entry);
}
#endif

#ifdef OWRT_RUST_PPE
static unsigned int nodes(void *entry)
{
	struct xa_node *node;
	unsigned int i, size = 1;

	if (!xa_is_node(entry))
		return 0;
	node = xa_to_node(entry);
	if (node->shift)
		for (i = 0; i < XA_CHUNK_SIZE; i++)
			size += nodes(rcu_dereference_raw(node->slots[i]));
	return size;
}
#endif

static void usage(int n)
{
#ifdef OWRT_RUST_PPE
	struct ppe_linux *l = os(hw.ppe[n]);
	unsigned long index;
	void *e;
	unsigned int rows = 0, children = 0, bytes = 0;

	xa_for_each(&l->rules, index, e) {
		rows++;
		bytes += ksize(e);
	}
	xa_for_each(&l->children, index, e) {
		children++;
		bytes += ksize(e);
	}
	pr_info("PPE-LAB Rust control=%zu state=%zu rules=%u children=%u slab_payload=%u xa_bytes=%zu\n",
		sizeof(*l), state_len, rows, children, bytes,
		(nodes(l->rules.xa_head) + nodes(l->children.xa_head)) * sizeof(struct xa_node));
#else
	struct mtk_ppe *p = hw.ppe[n];
	struct mtk_flow_entry *entry;
	unsigned int i, slots, rows = 0, bytes = 0;

	for (i = 0; i < MTK_PPE_ENTRIES / soc.hash_offset; i++)
		hlist_for_each_entry(entry, &p->foe_flow[i], list) {
			rows++;
			bytes += ksize(entry);
		}
	rcu_read_lock();
	slots = rcu_dereference(hw.flow_table.tbl)->size;
	rcu_read_unlock();
	pr_info("PPE-LAB C control=%zu row=%zu hlist=%zu acct=%zu rules=%u slab_payload=%u rht_slots=%u\n",
		sizeof(*p), sizeof(*entry), sizeof(struct hlist_head),
		sizeof(struct mtk_foe_accounting), rows, bytes, slots);
#endif
}

struct lab lab_state = {
	.init = probe, .exit = teardown, .life = lifecycle, .tc = flower,
	.setup = mtk_eth_setup_tc, .block = bind_block, .rx = receive, .check = limited_rx,
	.dump = dump, .open_bind = open_bind, .usage = usage,
#ifndef OWRT_RUST_PPE
	.hash = original_hash,
#endif
};
