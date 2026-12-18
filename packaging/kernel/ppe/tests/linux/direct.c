// SPDX-License-Identifier: GPL-2.0-only
/* Test-only late initcall linked NEXT TO (not into) the production objects.
 * No substitution of readl, writel, DMA, forward paths or TC functions.
 * Only RAM-backed registers on a diskless QEMU virt machine. */
#ifndef PPE_DIRECT_TEST
#error Never include this object in a product
#endif
#include <linux/delay.h>
#include <linux/kthread.h>
#include <linux/module.h>
#include <linux/of.h>
#include <linux/dma-mapping.h>
#include <linux/platform_device.h>
#include <net/pkt_cls.h>
#include <net/flow_offload.h>
#include "mtk_eth_soc.h"
#include "mtk_ppe_regs.h"

#ifdef OWRT_RUST_PPE
#define PROFILE "rust"
#else
#define PROFILE "c"
#endif

struct direct_keys {
	struct flow_dissector_key_control ctrl;
	struct flow_dissector_key_meta meta;
	struct flow_dissector_key_basic basic;
	struct flow_dissector_key_ipv4_addrs ipv4;
	struct flow_dissector_key_ports ports;
};
#define OFFSET(field, id) [FLOW_DISSECTOR_KEY_##id] = offsetof(struct direct_keys, field)
static struct flow_dissector layout = {
	.used_keys = BIT_ULL(FLOW_DISSECTOR_KEY_META) | BIT_ULL(FLOW_DISSECTOR_KEY_CONTROL) |
		BIT_ULL(FLOW_DISSECTOR_KEY_BASIC) | BIT_ULL(FLOW_DISSECTOR_KEY_IPV4_ADDRS) |
		BIT_ULL(FLOW_DISSECTOR_KEY_PORTS),
	.offset = { OFFSET(ctrl, CONTROL), OFFSET(meta, META), OFFSET(basic, BASIC),
		    OFFSET(ipv4, IPV4_ADDRS), OFFSET(ports, PORTS) }
};

static struct mtk_eth hw;
static const struct mtk_soc_data soc = {
	.version = 2, .offload_version = 2, .hash_offset = 4,
	.foe_entry_size = 96, .ppe_num = 2, .has_accounting = true,
};
static const struct net_device_ops net_ops;
static atomic_t completed_reads, phase;
static int bind_tries, stats_calls, bind_reads;
static DECLARE_COMPLETION(ready);

/* Approximate only completion of the read-clear port. This does not model
 * the FE, packet forwarding, burst ordering, or cache coherence. This is a
 * vCPU thread: a busy QEMU host can deschedule it past the driver's atomic
 * MIB budget. The driver then retries the bind on a later packet and
 * credits a late counter read on a later TC poll, as on a slow port.
 * Phase 0 (binding): every completion returns a stale 1 B / 1 packet that
 * must never reach the flow. Phase 1: the first completion carries the
 * flow's counters and moves to phase 2, where completions return zero. */
static int complete_serial(void *ptr)
{
	void __iomem *base = ptr;

	complete(&ready);
	while (!kthread_should_stop()) {
		u32 v = readl(base + MTK_PPE_MIB_SER_CR);

		if (v & MTK_PPE_MIB_SER_CR_ST) {
			bool counts = atomic_cmpxchg(&phase, 1, 2) == 1;
			bool stale = !counts && atomic_read(&phase) == 0;

			atomic_inc(&completed_reads);
			writel(counts ? 4096 : stale, base + MTK_PPE_MIB_SER_R0);
			writel(counts ? 4 << 16 : stale << 16, base + MTK_PPE_MIB_SER_R1);
			writel(v & ~MTK_PPE_MIB_SER_CR_ST, base + MTK_PPE_MIB_SER_CR);
		}
		cpu_relax();
		cond_resched();
	}
	return 0;
}

static int direct_flow(struct mtk_ppe *ppe, struct sk_buff *skb, struct flow_rule *r)
{
	const u8 mac[] = {2, 0, 0, 0, 1, 2, 2, 0, 0, 0, 1, 3};
	struct direct_keys key = {
		.ctrl.addr_type = FLOW_DISSECTOR_KEY_IPV4_ADDRS,
		.basic.ip_proto = IPPROTO_TCP,
		.ipv4.src = htonl(0x0a000002), .ipv4.dst = htonl(0xc0000271),
		.ports.src = htons(12345), .ports.dst = htons(443),
	}, mask = {};
	struct flow_cls_offload req = { .command = FLOW_CLS_REPLACE, .cookie = 11, .rule = r };
	struct flow_action_entry *a = r->action.entries;
	/* C hash 9196 plus the fourth way. */
	const int id = 9199;
	struct mtk_foe_entry *e = mtk_foe_get_entry(ppe, id);
	int i, rc, destroy;

	r->match = (struct flow_match) { .dissector = &layout, .key = &key, .mask = &mask };
	for (i = 0; i < 3; i++) {
		a[i].id = FLOW_ACTION_MANGLE;
		a[i].mangle.htype = FLOW_ACT_MANGLE_HDR_TYPE_ETH;
		a[i].mangle.offset = i * 4;
		memcpy(&a[i].mangle.val, mac + i * 4, 4);
	}
	a[3].id = FLOW_ACTION_MANGLE;
	a[3].mangle.htype = FLOW_ACT_MANGLE_HDR_TYPE_IP4;
	a[3].mangle.offset = 12;
	a[3].mangle.val = htonl(0xc6336407);
	a[4].id = FLOW_ACTION_REDIRECT;
	a[4].dev = hw.netdev[0];

	rc = mtk_flow_offload_cmd(&hw, &req, 1);
	if (rc)
		return rc;
	skb_put_zero(skb, 32);
	skb_reset_mac_header(skb);
	skb_pull(skb, ETH_HLEN);
	e->ipv4.orig.src_ip = ntohl(key.ipv4.src);
	e->ipv4.orig.dest_ip = ntohl(key.ipv4.dst);
	e->ipv4.orig.ports = 0x303901bb;
	WRITE_ONCE(e->ib1, BIT(28));
	mtk_w32(&hw, 0xfd, 0x10);
	/* Later packets of the same flow, past the HZ / 10 RX admission. */
	for (bind_tries = 1; bind_tries <= 20; bind_tries++) {
		__mtk_ppe_check_skb(ppe, skb, id);
		if (FIELD_GET(MTK_FOE_IB1_STATE, e->ib1) == MTK_FOE_STATE_BIND)
			break;
		msleep(120);
	}
	rc = -EINVAL;
	if (FIELD_GET(MTK_FOE_IB1_STATE, e->ib1) != MTK_FOE_STATE_BIND ||
	    e->ipv4.new.src_ip != 0xc6336407 || !(e->ipv4.ib2 & MTK_FOE_IB2_MIB_CNT_V2))
		goto clear;
	/* Counters accumulate in req. A late read is credited exactly once
	 * by a later poll; one more poll after that must add nothing. */
	req.command = FLOW_CLS_STATS;
	/* A bound flow has no read in flight: every bind read completed. */
	bind_reads = atomic_read(&completed_reads);
	if (bind_reads < 1 || bind_reads > bind_tries)
		goto clear;
	atomic_set(&phase, 1);
	for (stats_calls = 1; stats_calls <= 20; stats_calls++) {
		if (mtk_flow_offload_cmd(&hw, &req, 0))
			goto clear;
		if (req.stats.bytes)
			break;
		msleep(20);
	}
	if (req.stats.bytes != 4096 || req.stats.pkts != 4 || atomic_read(&phase) != 2 ||
	    mtk_flow_offload_cmd(&hw, &req, 0) || req.stats.bytes != 4096 || req.stats.pkts != 4)
		goto clear;
	rc = 0;
clear:
	req.command = FLOW_CLS_DESTROY;
	destroy = mtk_flow_offload_cmd(&hw, &req, 0);
	return rc ?: destroy ?: (e->ib1 & MTK_FOE_IB1_STATE ? -EINVAL : 0);
}

static int __init test_direct(void)
{
	struct platform_device *pdev;
	struct task_struct *worker;
	struct sk_buff *skb = NULL;
	struct flow_rule *r = NULL;
	int i, rc = -ENOMEM;
	bool cookies = false;

	if (!of_machine_is_compatible("linux,dummy-virt") || num_online_cpus() != 2)
		return 0;
	pdev = platform_device_register_simple("ppe-direct", PLATFORM_DEVID_NONE, NULL, 0);
	if (IS_ERR(pdev))
		return PTR_ERR(pdev);
	hw.dev = &pdev->dev;
	hw.soc = &soc;
	hw.dev->dma_mask = &hw.dev->coherent_dma_mask;
	if (dma_set_mask_and_coherent(hw.dev, DMA_BIT_MASK(32)))
		goto out;
	hw.base = (void __iomem *)devm_kzalloc(hw.dev, 0x1000, GFP_KERNEL);
	hw.netdev[0] = alloc_etherdev(sizeof(struct mtk_mac));
	skb = alloc_skb(128, GFP_KERNEL);
	r = flow_rule_alloc(5);
	if (!hw.base || !hw.netdev[0] || !skb || !r)
		goto out;
	hw.netdev[0]->netdev_ops = &net_ops;
	for (i = 0; i < 2; i++) {
		hw.ppe[i] = mtk_ppe_init(&hw, hw.base + (i + 1) * 0x400, i);
		if (!hw.ppe[i])
			goto out;
		mtk_ppe_start(hw.ppe[i]);
		mtk_ppe_update_mtu(hw.ppe[i], 1500);
	}
	if (mtk_eth_offload_init(&hw, 0))
		goto out;
	cookies = true;
	migrate_disable();
	worker = kthread_create(complete_serial, hw.ppe[1]->base, "ppe-serial");
	if (IS_ERR(worker)) {
		migrate_enable();
		goto out;
	}
	kthread_bind(worker, smp_processor_id() ^ 1);
	wake_up_process(worker);
	wait_for_completion(&ready);
	rc = direct_flow(hw.ppe[1], skb, r);
	/* Do not stop the port with a read still in flight. */
	for (i = 0; i < 100 && (readl(hw.ppe[1]->base + MTK_PPE_MIB_SER_CR) &
				MTK_PPE_MIB_SER_CR_ST); i++)
		msleep(10);
	if (i == 100)
		rc = -ETIMEDOUT;
	kthread_stop(worker);
	migrate_enable();
	/* At most one read per bind attempt and per poll (plus the final poll);
	 * exactly the bind clear and two counter reads without a timeout. */
	i = atomic_read(&completed_reads) - bind_reads;
	if (!rc && (i < 2 || i > stats_calls + 1 ||
		    (bind_tries == 1 && stats_calls == 1 && i != 2)))
		rc = -EINVAL;
out:
	for (i = 0; i < 2; i++)
		if (mtk_ppe_stop(hw.ppe[i]))
			rc = -ETIMEDOUT;
	if (cookies) {
#ifndef OWRT_RUST_PPE
		rhashtable_destroy(&hw.flow_table);
#endif
	}
	mtk_ppe_deinit(&hw);
	if (hw.netdev[0])
		free_netdev(hw.netdev[0]);
	kfree(r);
	kfree_skb(skb);
	platform_device_unregister(pdev);
	pr_info("PPE-DIRECT %s rc=%d reads=%d binds=%d polls=%d\n", PROFILE, rc,
		atomic_read(&completed_reads), bind_tries, stats_calls);
	return rc;
}
late_initcall(test_direct);
