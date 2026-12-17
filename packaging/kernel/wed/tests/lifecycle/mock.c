// SPDX-License-Identifier: GPL-2.0-only
/* Test the published ABI with real Linux locking, regmap and DMA. The guest
 * has no MediaTek hardware. Stand in for DT supplies, WO, Ethernet and WLAN. */
#include <linux/module.h>
#include <linux/dma-mapping.h>
#include <linux/kthread.h>
#include <linux/rtnetlink.h>
/* This guest has no PCI host. The consumer supplies its domain as bus number. */
#undef pci_domain_nr
#define pci_domain_nr(b) ((int)(b)->number)
#include "wed_rs/bridge.c"
#include "wed_rs/dma/bridge.h"
#include "reference.h"

MODULE_DESCRIPTION("WED registry and recovery tests");
MODULE_LICENSE("GPL");
#define CHECK(x) WARN_ON_ONCE(!(x))
static struct mtk_wed_device d;
static struct mtk_wed_hw hw, extra[2];
static struct mtk_eth eth;
static struct platform_device *wifi;
static u32 wdma[1024], regs[4096], windows[5][4];
static int rx, tx, offload, fe, fail, stopped;
static bool stuck, quarantine, split, fail_attach;
module_param(split, bool, 0);
module_param(fail_attach, bool, 0);
module_param(quarantine, bool, 0);

void mtk_eth_set_dma_device(struct mtk_eth *e, struct device *dev)
{
	rtnl_lock();
	CHECK(mtk_wed_flow_add(0) == -ENODEV);
	e->dma_dev = dev;
	rtnl_unlock();
}

int mtk_flow_offload_cmd(struct mtk_eth *e, struct flow_cls_offload *f, int i)
{
	CHECK(e == &eth && i == 0);
	return -ENOSPC;
}

static struct mtk_ppe ppe;
static int hits;

void __mtk_ppe_check_skb(struct mtk_ppe *engine, struct sk_buff *skb, u16 hash)
{
	CHECK(engine == &ppe && hash == MTK_PPE_HASH_MASK);
	CHECK(skb->protocol == htons(ETH_P_IP) && skb_mac_header(skb) == skb->data);
	hits++;
}

static const struct mtk_wed_ops reference = {
	.setup_tc = mtk_wed_setup_tc,
	.ppe_check = mtk_wed_ppe_check,
};

static void test_flow(const struct mtk_wed_ops *driver)
{
	static const struct mtk_soc_data chip = { .offload_version = 2 };
	static struct net_device port;
	struct flow_block block = { .cb_list = LIST_HEAD_INIT(block.cb_list) };
	struct flow_block_offload cmd = {
		.command = FLOW_BLOCK_BIND,
		.binder_type = FLOW_BLOCK_BINDER_TYPE_CLSACT_EGRESS,
		.block = &block, .cb_list = LIST_HEAD_INIT(cmd.cb_list),
	};
	const u32 reason = MTK_PPE_CPU_REASON_HIT_UNBIND_RATE_REACHED;
	struct flow_block_cb *cb;
	struct sk_buff *skb = alloc_skb(ETH_HLEN, GFP_KERNEL);

	hits = 0;
	port.features = 0;
	eth.soc = &chip;
	eth.ppe[0] = &ppe;
	CHECK(skb);
	driver->ppe_check(&d, NULL, reason, 0);
	skb_put_zero(skb, ETH_HLEN - 1);
	if (driver != &reference)
		driver->ppe_check(&d, skb, reason, 0);
	skb_put_zero(skb, 1);
	((struct ethhdr *)skb->data)->h_proto = htons(ETH_P_IP);
	driver->ppe_check(&d, skb, 0, 0);
	if (driver != &reference)
		driver->ppe_check(&d, skb, reason, 65536);
	CHECK(!hits && !skb->protocol);
	driver->ppe_check(&d, skb, reason, MTK_PPE_ENTRIES);
	CHECK(!hits && skb->protocol == htons(ETH_P_IP) && skb_mac_header(skb) == skb->data);
	eth.ppe[0] = NULL;
	skb->protocol = 0;
	driver->ppe_check(&d, skb, reason, 0);
	CHECK(!hits && skb->protocol == htons(ETH_P_IP));
	eth.ppe[0] = &ppe;
	ppe.foe_check_time[MTK_PPE_HASH_MASK] = (u16)(jiffies - HZ);
	driver->ppe_check(&d, skb, reason, MTK_PPE_HASH_MASK);
	CHECK(hits == 1);
	kfree_skb(skb);

	rtnl_lock();
	CHECK(driver->setup_tc(&d, &port, TC_SETUP_FT, &cmd) == -EOPNOTSUPP);
	cmd.binder_type = FLOW_BLOCK_BINDER_TYPE_CLSACT_INGRESS;
	CHECK(driver->setup_tc(&d, &port, TC_SETUP_CLSFLOWER, NULL) == -EOPNOTSUPP);
	hw.version = 1;
	CHECK(driver->setup_tc(&d, &port, TC_SETUP_FT, &cmd) == -EOPNOTSUPP);
	hw.version = 2;
	CHECK(!driver->setup_tc(&d, &port, TC_SETUP_FT, &cmd));
	list_splice_init(&cmd.cb_list, &block.cb_list);
	cb = list_first_entry(&block.cb_list, struct flow_block_cb, list);
	CHECK(!driver->setup_tc(&d, &port, TC_SETUP_BLOCK, &cmd));
	CHECK(cb->refcnt == 2 && list_empty(&cmd.cb_list));
	if (driver != &reference) {
		cb->refcnt = UINT_MAX;
		CHECK(driver->setup_tc(&d, &port, TC_SETUP_BLOCK, &cmd) == -EOVERFLOW);
		CHECK(cb->refcnt == UINT_MAX);
		cb->refcnt = 2;
	}
	CHECK(cb->cb(TC_SETUP_CLSFLOWER, NULL, cb->cb_priv) == -EOPNOTSUPP);
	port.features = NETIF_F_HW_TC;
	CHECK(cb->cb(TC_SETUP_FT, NULL, cb->cb_priv) == -EOPNOTSUPP);
	CHECK(cb->cb(TC_SETUP_CLSFLOWER, NULL, cb->cb_priv) == -ENOSPC);
	cmd.command = FLOW_BLOCK_UNBIND;
	CHECK(!driver->setup_tc(&d, &port, TC_SETUP_BLOCK, &cmd));
	CHECK(cb->refcnt == 1 && list_empty(&cmd.cb_list));
	CHECK(cb->cb(TC_SETUP_CLSFLOWER, NULL, cb->cb_priv) == -ENOSPC);
	CHECK(!driver->setup_tc(&d, &port, TC_SETUP_FT, &cmd));
	CHECK(!cb->refcnt && list_empty(&block.cb_list));
	if (driver == &reference)
		CHECK(list_empty(cmd.driver_block_list));
	/* tcf_block_unbind replays deletion after the last unbind. */
	CHECK(!cb->cb_priv && cb->cb(TC_SETUP_CLSFLOWER, NULL, cb->cb_priv) == -EOPNOTSUPP);
	list_del(&cb->list);
	flow_block_cb_free(cb);
	CHECK(driver->setup_tc(&d, &port, TC_SETUP_FT, &cmd) == -ENOENT);
	if (driver != &reference) {
		/* tcf_block_bind can unwind before publishing to the block. */
		cmd.command = FLOW_BLOCK_BIND;
		CHECK(!driver->setup_tc(&d, &port, TC_SETUP_BLOCK, &cmd));
		cb = list_first_entry(&cmd.cb_list, struct flow_block_cb, list);
		CHECK(cb->release && cb->cb_priv && list_empty(&cb->driver_list));
		list_del(&cb->list);
		list_del(&cb->driver_list);
		flow_block_cb_free(cb);
	}
	rtnl_unlock();
	pr_info("WED TC and PPE playback passed candidate=%d\n", driver != &reference);
}

int __wrap_wed_dma_dlm(struct mtk_wed_device *dev, u64 *start, u64 *bytes);
int __wrap_wed_dma_dlm(struct mtk_wed_device *dev, u64 *start, u64 *bytes)
{
	*start = 0x151e8000;
	*bytes = 0x2000;
	return fail == 1 ? -ENOENT : 0;
}

int __wrap_wed_linux_wo_init(struct mtk_wed_device *dev);
int __wrap_wed_linux_wo_init(struct mtk_wed_device *dev)
{
	if (fail == 2)
		return -EIO;
	if (fail_attach) {
		fail_attach = false;
		return -EHWPOISON;
	}
	dev->hw->wed_wo = (void *)dev->hw;
	return 0;
}

bool __wrap_wed_linux_wo_stop_cpu(struct mtk_wed_device *dev);
bool __wrap_wed_linux_wo_stop_cpu(struct mtk_wed_device *dev)
{
	stopped++;
	return true;
}

void __wrap_wed_linux_wo_deinit(struct mtk_wed_device *dev);
void __wrap_wed_linux_wo_deinit(struct mtk_wed_device *dev)
{
	CHECK(stopped == 1);
	stopped = 0;
	dev->hw->wed_wo = NULL;
}

int __wrap_wed_linux_send(struct mtk_wed_device *dev, u32 cmd, const void *data, int len, bool wait);
int __wrap_wed_linux_send(struct mtk_wed_device *dev, u32 cmd, const void *data, int len, bool wait)
{
	CHECK(dev->hw->wed_wo && data && len > 0);
	return fail == 4 ? -EIO : 0;
}

bool __wrap_wed_rs_hw_enable_pcie(struct mtk_wed_device *dev, u32 mask);
bool __wrap_wed_rs_hw_enable_pcie(struct mtk_wed_device *dev, u32 mask)
{
	return true;
}

static int read_reg(void *ctx, unsigned int reg, unsigned int *v)
{
	*v = reg == MTK_WED_SCR0 + 4 ? 1 : regs[reg / 4];
	return 0;
}

static int write_reg(void *ctx, unsigned int reg, unsigned int v)
{
	regs[reg / 4] = reg == MTK_WED_RESET && !stuck ? 0 : v;
	return 0;
}

static const struct regmap_config config = {
	.reg_bits = 32, .val_bits = 32, .reg_stride = 4, .max_register = sizeof(regs) - 4,
	.reg_read = read_reg, .reg_write = write_reg, .fast_io = true,
};

static u32 init_tx(void *buf, dma_addr_t addr, int id)
{
	CHECK(id == 4096 + tx);
	tx++;
	return 76;
}

static u32 init_rx(struct mtk_wed_device *dev, int size)
{
	CHECK(!rx && size == dev->wlan.rx_npkt);
	if (fail == 3)
		return -ENOMEM;
	rx = size;
	return 0;
}

static void drop_rx(struct mtk_wed_device *dev)
{
	CHECK(rx == dev->wlan.rx_npkt);
	rx = 0;
}

static int enable(struct mtk_wed_device *dev)
{
	CHECK(!offload++);
	if (fail == 6) {
		WRITE_ONCE(dev->last_error, -EIO);
		regs[MTK_WED_EXT_INT_MASK / 4] = 0;
	}
	return fail == 5;
}

static void disable(struct mtk_wed_device *dev) { CHECK(!--offload); }

static int reset_radio(struct mtk_wed_device *dev)
{
	ASSERT_RTNL();
	CHECK(!fe++);
	rtnl_unlock();
	CHECK(mtk_wed_flow_add(0) == hw.flow_id);
	mtk_wed_flow_remove(hw.flow_id);
	rtnl_lock();
	return fail == 7 ? -ETIMEDOUT : 0;
}

static void complete_radio(struct mtk_wed_device *dev) { CHECK(!--fe); }

/* Execute the patched Ethernet worker itself. No netdevs are running.
 * Every side effect after the handshake must be absent on failure. */
static int prepared, restarted, linked;
static void mtk_prepare_for_reset(struct mtk_eth *e)
{
	ASSERT_RTNL();
	CHECK(e == &eth && fe && test_bit(MTK_RESETTING, &e->state));
	prepared++;
}
#define mtk_hw_dump(e) do {} while (0)
#define mtk_stop(dev) WARN_ON_ONCE(1)
#define mtk_open(dev) WARN_ON_ONCE(1)
#define mtk_hw_init(e, reset) do { CHECK(prepared == 1 && (reset)); restarted++; } while (0)
#define mtk_r32(e, reg) 0U
#define mtk_w32(e, val, reg) do { CHECK(restarted == 1 && !(val)); linked++; } while (0)
#include "worker.h"
#undef mtk_hw_dump
#undef mtk_stop
#undef mtk_open
#undef mtk_hw_init
#undef mtk_r32
#undef mtk_w32

static void test_worker(void)
{
	fail = 7;
	mtk_pending_work(&eth.pending_work);
	CHECK(!prepared && !restarted && !linked && !fe);
	CHECK(!test_bit(MTK_RESETTING, &eth.state));
	fail = 0;
	mtk_pending_work(&eth.pending_work);
	CHECK(prepared == 1 && restarted == 1 && linked == 1 && !fe);
	CHECK(!test_bit(MTK_RESETTING, &eth.state));
	pr_info("WED FE timeout skipped hardware reset, retry completed\n");
}

static void prepare(void)
{
	tx = 0;
	d.wlan.bus_type = MTK_WED_BUS_AXI;
	d.wlan.platform_dev = wifi;
	d.wlan.rx_nbuf = 65536;
	d.wlan.rx_npkt = MTK_WED_AX3000T_RX_NPKT;
	d.wlan.ax_rx_ring_size = MTK_WED_AX3000T_RX_RING_SIZE;
	d.wlan.nbuf = d.wlan.token_start = 4096;
	d.wlan.rx_size = SKB_WITH_OVERHEAD(2048);
	d.wlan.init_buf = init_tx;
	d.wlan.init_rx_buf = init_rx;
	d.wlan.release_rx_buf = drop_rx;
	d.wlan.offload_enable = enable;
	d.wlan.offload_disable = disable;
	d.wlan.reset = reset_radio;
	d.wlan.reset_complete = complete_radio;
}

static DECLARE_COMPLETION(attempt);
static DECLARE_COMPLETION(done);

static int concurrent_detach(void *unused)
{
	CHECK(!mutex_trylock(&binding));
	complete(&attempt);
	mtk_wed_device_detach(&d);
	kthread_complete_and_exit(&done, 0);
}

static void run(void)
{
	int i, old;
	struct task_struct *worker;

	prepare();
	hw.dev->links.status = DL_DEV_UNBINDING;
	CHECK(mtk_wed_device_attach(&d) == -ENODEV && !hw.wed_dev);
	hw.dev->links.status = DL_DEV_DRIVER_BOUND;
	d.wlan.ax_rx_ring_size++;
	CHECK(mtk_wed_device_attach(&d) == -EINVAL && !hw.wed_dev);
	for (fail = 1; fail <= 2; fail++) {
		prepare();
		CHECK(mtk_wed_device_attach(&d) == (fail == 1 ? -ENOENT : -EIO));
		CHECK(!d.ops && !hw.wed_dev && !hw.wed_wo && !isolated);
	}
	fail = 0;
	prepare();
	CHECK(!mtk_wed_device_attach(&d));
	CHECK(tx == 4096 && d.hw == &hw && d.ops == &ops && hw.wed_dev == &d);
	CHECK(mtk_wed_device_rx_ring_setup(&d, -1, (void *)windows, false) == -EINVAL);
	for (i = 0; i < 2; i++) {
		CHECK(!mtk_wed_device_tx_ring_setup(&d, i, (void *)windows[i], false));
		CHECK(!mtk_wed_device_rx_ring_setup(&d, i, (void *)windows[i+2], false));
		CHECK(d.rx_ring[i].size == d.wlan.ax_rx_ring_size);
	}
	CHECK(!mtk_wed_device_txfree_ring_setup(&d, (void *)windows[4]));
	for (fail = 3; fail <= 4; fail++) {
		int saved = fail;

		mtk_wed_device_start(&d, 123);
		CHECK(!d.running && d.last_error == (fail == 3 ? -ENOMEM : -EIO));
		CHECK(mtk_wed_flow_add(0) == d.last_error);
		CHECK(!regs[MTK_WED_INT_MASK / 4] && !regs[MTK_WED_WPDMA_INT_MASK / 4]);
		mtk_wed_device_irq_set_mask(&d, 123);
		CHECK(!regs[MTK_WED_INT_MASK / 4]);
		fail = 0;
		mtk_wed_device_dma_reset(&d);
		CHECK(!d.last_error && !rx);
		fail = saved;
	}
	mtk_wed_device_start(&d, 123);
	CHECK(d.running && rx && !d.last_error);
	test_flow(&reference);
	test_flow(d.ops);
	CHECK(mtk_wed_flow_add(0) == -ETIMEDOUT && !offload && !hw.num_flows);
	fail = 6;
	CHECK(mtk_wed_flow_add(0) == -EIO && !offload && !hw.num_flows);
	CHECK(!regs[MTK_WED_EXT_INT_MASK / 4]);
	WRITE_ONCE(d.last_error, 0);
	fail = 0;
	CHECK(mtk_wed_flow_add(0) == hw.flow_id && mtk_wed_flow_add(0) == hw.flow_id && hw.num_flows == 2);
	mtk_wed_flow_remove(hw.flow_id);
	CHECK(offload == 1);
	mtk_wed_flow_remove(hw.flow_id);
	mtk_wed_flow_remove(hw.flow_id);
	CHECK(!offload && !hw.num_flows);
	test_worker();
	stuck = true;
	mtk_wed_device_dma_reset(&d);
	CHECK(d.last_error == -ETIMEDOUT && rx);
	CHECK(mtk_wed_device_tx_ring_setup(&d, 0, (void *)windows, true) == -ETIMEDOUT);
	stuck = false;
	mtk_wed_device_dma_reset(&d);
	CHECK(!d.last_error && !rx);
	mtk_wed_device_start(&d, 123);
	CHECK(d.running && rx && mtk_wed_flow_add(0) == hw.flow_id);
	old = hw.flow_id;
	mtk_wed_bind_lock();
	rtnl_lock();
	CHECK(!mtk_wed_fe_reset());
	worker = kthread_run(concurrent_detach, NULL, "wed-release");
	CHECK(!IS_ERR(worker));
	CHECK(wait_for_completion_timeout(&attempt, 5 * HZ));
	CHECK(!completion_done(&done) && d.ops && fe == 1);
	mtk_wed_fe_reset_complete();
	rtnl_unlock();
	mtk_wed_bind_unlock();
	CHECK(wait_for_completion_timeout(&done, 5 * HZ));
	CHECK(!fe && !d.ops && !offload && !rx);
	prepare();
	CHECK(!mtk_wed_device_attach(&d));
	CHECK(hw.flow_id != old && mtk_wed_flow_add(0) == hw.flow_id);
	mtk_wed_flow_remove(old);
	CHECK(hw.num_flows == 1 && offload == 1);
	mtk_wed_flow_remove(hw.flow_id);
	mtk_wed_device_stop(&d);
	mtk_wed_device_detach(&d);
	CHECK(!d.ops && !hw.wed_dev && !hw.wed_wo && !offload && !rx && !isolated);
	CHECK(mtk_wed_flow_add(0) == -ENODEV && debug_locks);
}

static int __init install(void)
{
	wifi = platform_device_register_simple("wed-radio", -1, NULL, 0);
	CHECK(!IS_ERR(wifi));
	hw.dev = root_device_register("wed-platform");
	CHECK(!IS_ERR(hw.dev));
	CHECK(!dma_coerce_mask_and_coherent(hw.dev, DMA_BIT_MASK(32)));
	hw.regs = regmap_init(hw.dev, NULL, NULL, &config);
	CHECK(!IS_ERR(hw.regs));
	hw.dev->links.status = DL_DEV_DRIVER_BOUND;
	hw.version = 2;
	hw.soc = &soc[2];
	hw.wdma = (void *)wdma;
	hw.eth = &eth;
	eth.dma_dev = eth.dev = hw.dev;
	slots[0] = &hw;
	rcu_assign_pointer(mtk_soc_wed_ops, &ops);
	if (split) {
		int i;

		/* Sequential tests only. All three slots share one synthetic BAR. */
		for (i = 1; i < ARRAY_SIZE(slots); i++) {
			extra[i - 1] = hw;
			extra[i - 1].index = i;
			slots[i] = &extra[i - 1];
		}
	} else if (!quarantine) {
		run();
	} else {
		prepare();
		CHECK(!mtk_wed_device_attach(&d));
		mtk_wed_device_start(&d, 123);
		CHECK(rx && d.running);
		stuck = true;
		mtk_wed_device_detach(&d);
		CHECK(mtk_wed_device_error(&d) == -ETIMEDOUT);
		CHECK(!d.ops && !hw.wed_dev && isolated == BIT(0) && rx && stopped);
		prepare();
		CHECK(mtk_wed_radio_isolated(-1) && !mtk_wed_radio_isolated(0));
		CHECK(mtk_wed_device_attach(&d) == -EHWPOISON && !hw.wed_dev);
		CHECK(mtk_wed_device_error(&d) == -EHWPOISON);
		CHECK(mtk_wed_flow_add(0) == -ENODEV && debug_locks);
	}
	return 0;
}

static void __exit uninstall(void)
{
	rcu_assign_pointer(mtk_soc_wed_ops, NULL);
	synchronize_rcu();
	regmap_exit(hw.regs);
	platform_device_unregister(wifi);
	root_device_unregister(hw.dev);
}
module_init(install);
module_exit(uninstall);
