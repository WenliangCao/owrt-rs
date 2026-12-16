// SPDX-License-Identifier: GPL-2.0-only
/* Execute the extracted mt7915 recovery callers using actual Linux work,
 * completions, RTNL and IRQ spinlocks. Only the radio, queue operations
 * and timeout injection are synthetic. No WED device is required.
 */
#include <linux/bitfield.h>
#include <linux/completion.h>
#include <linux/debug_locks.h>
#include <linux/delay.h>
#include <linux/idr.h>
#include <linux/interrupt.h>
#include <linux/netdevice.h>
#include <linux/skbuff.h>
#include <linux/module.h>
#include <linux/rtnetlink.h>
#include <linux/workqueue.h>
#include <net/mac80211.h>
#include <net/cfg80211.h>

#ifndef CONFIG_PROVE_LOCKING
#error Use the diagnostic guest kernel
#endif

MODULE_DESCRIPTION("mt7915 WED recovery and teardown regression tests");
MODULE_LICENSE("GPL");

#define CHECK(expr) do { if (!(expr)) { \
	pr_err("WED-FAIL %d %s\n", __LINE__, #expr); return -EINVAL; } } while (0)

enum { MT76_RESET, MT76_REMOVED, MT76_STATE_INITIALIZED, MT76_STATE_WED_RESET,
       MT76_STATE_RUNNING, MT76_STATE_MCU_RUNNING, MT76_MCU_RESET, MT76_STATE_WED_STALLED, MT76_STATE_REGISTERED };
enum { MT_BAND0, MT_BAND1, MT_BAND2, __MT_MAX_BAND, MT_TXQ_PSD, __MT_TXQ_MAX = 2, __MT_MCUQ_MAX = 3 };
enum { MT_INT_RX_DONE_MCU = 1, MT_INT_TX_DONE_MCU = 2, MT_INT_MCU_CMD = 4,
       MT_INT_BAND0_RX_DONE = 8, MT_INT_BAND1_RX_DONE = 16,
       MT_INT_TX_DONE_BAND0 = 32, MT_INT_TX_DONE_BAND1 = 64 };
enum { MT_MCU_CMD_WA_WDT = 1, MT_MCU_CMD_STOP_DMA, MT_MCU_CMD_RESET_DONE,
       MT_MCU_CMD_RECOVERY_DONE, MT_MCU_CMD_NORMAL_STATE };
enum { MT76_WED_Q_TX, MT76_WED_Q_TXFREE, MT76_WED_Q_RX, MT76_WED_RRO_Q_DATA,
       MT76_WED_RRO_Q_MSDU_PG, MT76_WED_RRO_Q_IND };
#define MT_QFLAG_WED BIT(15)
#define MT_QFLAG_WED_RING GENMASK(3,0)
#define MT_QFLAG_WED_TYPE GENMASK(7,4)
struct mtk_wed_device {
	struct { int reg_base; } tx_ring[2], rx_ring[2], txfree_ring;
	int last_error;
	bool active;
	struct { u16 token_start; } wlan;
};
struct mt76_queue_buf { dma_addr_t addr; int len; };
struct mt76_dev;
struct mt76_queue {
	spinlock_t lock;
	bool data, txfree, blocked;
	int ndesc, queued, wed_regs, head;
	u16 flags;
	struct mtk_wed_device *wed;
};
struct mt76_txwi_cache { u8 qid, phy_idx; };
struct mt76_mmio {
	struct mtk_wed_device wed;
	struct completion wed_reset, wed_reset_complete;
	spinlock_t irq_lock;
	struct mt76_queue *wed_queues;
};
struct mt76_sband { struct ieee80211_supported_band sband; };
struct mt76_worker {
	struct task_struct *task;
	void (*fn)(struct mt76_worker *);
	unsigned long state;
};
struct mt76_testmode_data {
	int tx_pending, tx_done, tx_queued;
	struct sk_buff *tx_skb;
};
struct mt76_phy {
	struct mt76_dev *dev;
	struct ieee80211_hw *hw;
	struct {
		bool has_2ghz, has_5ghz, has_6ghz;
	} cap;
	struct mt76_sband sband_2g, sband_5g, sband_6g;
	struct mt76_testmode_data test;
	struct cfg80211_chan_def chandef, main_chandef;
	int *chan_state, dfs_state;
	bool offchannel, led_enabled;
	unsigned long state;
	void *priv;
	u8 band_idx;
	atomic_t mgmt_tx_pending;
	struct mt76_queue *q_tx[__MT_TXQ_MAX];
};
struct mt76_dev {
	struct mt76_phy phy;
	struct ieee80211_hw *hw;
	struct mt76_worker tx_worker;
	const struct mt76_driver_ops {
		int (*set_channel)(struct mt76_phy *);
	} *drv;
	struct mutex mutex;
	struct {
		wait_queue_head_t wait;
		struct sk_buff_head res_q;
		struct mutex mutex;
		int timeout;
	} mcu;
	const struct mt76_mcu_ops {
		int (*mcu_skb_prepare_msg)(struct mt76_dev *, struct sk_buff *, int, int *);
		int (*mcu_skb_send_msg)(struct mt76_dev *, struct sk_buff *, int, int *);
		int (*mcu_parse_response)(struct mt76_dev *, int, struct sk_buff *, int);
		int max_retry;
	} *mcu_ops;
	atomic_t bus_hung;
	struct { int idx; } global_wcid;
	struct mt76_mmio mmio;
	struct mt76_phy *phys[__MT_MAX_BAND];
	struct mt76_queue q_rx[4], *q_mcu[__MT_MCUQ_MAX];
	struct napi_struct tx_napi, napi[4];
	struct tasklet_struct irq_tasklet;
	struct device *dev;
	struct idr token;
	spinlock_t token_lock;
	u16 token_start, token_size, token_count, wed_token_count;
	wait_queue_head_t tx_wait;
};
struct mt7915_phy { struct mt76_phy *mt76; int omac_mask; };
struct mt7915_dev {
	struct work_struct reset_work, dump_work, init_work;
	struct list_head sta_rc_list, twt_list;
	union { struct mt76_dev mt76; struct mt76_phy mphy; };
	struct mt7915_phy phy;
	bool hif2, dbdc_support;
	struct {
		bool hw_init_done, hw_full_reset, restart;
		u8 fe_state;
		int fe_status, state, wa_reset_count, wm_reset_count;
	} recovery;
};

static void noop_work(struct work_struct *work) { }

static struct mt7915_dev radio;
static struct mt76_mmio *const mmio = &radio.mt76.mmio;
static struct mtk_wed_device *const wed = &radio.mt76.mmio.wed;
static struct work_struct worker;
static DECLARE_COMPLETION(entered_wait);
static bool fail_ser, timeout_fe, timeout_wlan, stale;
static int wlan_result, injected_status __maybe_unused;

static int trigger_ser(struct mt7915_dev *dev, u8 band)
{
	ASSERT_RTNL();
	if (fail_ser)
		return -EIO;
	if (!timeout_fe)
		schedule_work(&worker);
	return 0;
}

/* Keep the wait as an opaque call, as in production. GCC 15 otherwise
 * specializes on one completion in this single translation unit.
 */
static __noipa unsigned long handshake_wait(struct completion *c, unsigned long budget)
{
	if (c == &mmio->wed_reset) {
		WARN_ON(budget != 20 * HZ || rtnl_is_locked());
		if (timeout_fe)
			return 0;
	} else {
		WARN_ON(c != &mmio->wed_reset_complete || budget != 3 * HZ);
		/* FE cannot issue the new completion until this observation. */
		stale = completion_done(c);
		complete(&entered_wait);
		if (timeout_wlan)
			return 0;
	}
	return wait_for_completion_timeout(c, budget);
}

#define wait_for_completion_timeout handshake_wait
#define mt7915_mcu_set_ser(dev, action, level, band) trigger_ser(dev, band)
#define mt76_wed_to_dev(w) container_of(w, struct mt76_dev, mmio.wed)

/* Record each queue owner's actions. An RX data ID can be transferred
 * to a different slot or band. All posted IDs become invalid together.
 */
enum failure { NONE, BUSY, WED_RESET, TX_SETUP, RX_SETUP, REFILL,
	       WO_STATS, WED_START, DETACH, FAULTS };
static enum failure fault;
static struct {
	int stopped, disabled, reset, unsafe_drain, cleanup, reconfigured, napi_joined;
	int irq_on, irq_removed, napi_off, tokens, start, freed, pinned;
	int hw_registered, hw_unregistered, worker_setup, scheduler, sched_null, warnings, led_cleaned;
	int status_flushed, wcid_cleaned, cleanup_order, led_order, status_order, wcid_order, hw_order;
	int registered_during_cleanup, napi_join_order, free_hw_order;
	int napi_on, parked, unparked, resumed, restarted, firmware, txfree;
} actions;

/* Capture the first stop or queue cleanup independently of the fake radio. */
static atomic_t stop_seen, tx_posted;
static struct work_struct overlap;
static int join_mcu(void);

static void first_stop(void)
{
	atomic_set(&stop_seen, 1);
}

static int __maybe_unused wait_idle(unsigned int budget)
{
	WARN_ON(budget != 1000 || !actions.disabled || !actions.stopped);
	return fault != BUSY;
}

static void reset_wed(void)
{
	actions.reset++;
	if (fault == WED_RESET)
		wed->last_error = -ETIMEDOUT;
}

static void cleanup_queue(struct mt76_queue *q)
{
	first_stop();
	if (wed->active && (!actions.stopped || !actions.reset || !actions.disabled ||
			    wed->last_error || (q && q->data && q->queued)))
		actions.unsafe_drain++;
	actions.cleanup++;
}

static int setup_rx(int i)
{
	struct mt76_queue *q = &radio.mt76.q_rx[i];

	actions.reconfigured++;
	if (fault == RX_SETUP && i == 1)
		return -EINVAL;
	q->queued = q->ndesc - 1 - (fault == REFILL && i == 1);
	return 0;
}

static int setup_tx(void)
{
	actions.reconfigured++;
	return fault == TX_SETUP ? -ENODEV : 0;
}

static void start_wed(u32 mask)
{
	WARN_ON(mask != 127);
	actions.start++;
	if (fault == WED_START)
		wed->last_error = -ENOMEM;
}

static void __maybe_unused detach_wed(void)
{
	WARN_ON(!actions.irq_removed || !actions.disabled || !actions.stopped);
	wed->active = false;
	if (wed->last_error != -EHWPOISON)
		wed->last_error = fault == DETACH ? -ETIMEDOUT : 0;
}

#define mt76_for_each_q_rx(m, i) for (i = 0; i < ARRAY_SIZE((m)->q_rx); i++)
#define is_mt7915(m) ((m)->mmio.wed.active && false)
#define is_mt798x(m) true
#define MT_WFDMA0_PCIE1(n) (n)
#define MT_WFDMA0(n) (n)
static u32 hif1_ofs __maybe_unused;
#define mt76_set(...) ((void)hif1_ofs)
#define mt76_wr(...) ((void)0)
#define mt76_rmw(...) ((void)0)
#define mt76_poll(dev, reg, mask, val, budget) wait_idle(budget)
#define mt7915_mcu_wed_enable_rx_stats(dev) (fault == WO_STATS ? -EIO : 0)
#define mt7915_irq_enable(dev, mask) do { actions.irq_on = (mask); } while (0)
#define mt7915_irq_disable(dev, mask) do { actions.irq_on &= ~(mask); } while (0)
#define mt7915_dma_enable(dev, reset) mt7915_dma_start(dev, reset, true)
#define mt7915_dma_disable(dev, force) (first_stop(), (void)actions.disabled++)
#define mt7915_wfsys_reset(dev) first_stop()
#define mtk_wed_device_active(w) ((w)->active)
#define mtk_wed_device_error(w) READ_ONCE((w)->last_error)
#define mtk_wed_device_stop(w) (first_stop(), (void)actions.stopped++)
#define mtk_wed_device_start(w, mask) start_wed(mask)
#define mtk_wed_device_dma_reset(w) reset_wed()
#define mtk_wed_device_detach(w) detach_wed()
#define mt76_worker_schedule(worker) ((void)0)
#define mt76_dev_phy(m, n) (&(m)->phy)
#define mt76_connac2_txwi_free(m, t, sta, list) ((void)actions.tokens++)
#define mt76_queue_tx_cleanup(d, q, flush) cleanup_queue(q)
#define mt76_queue_rx_cleanup(d, q) cleanup_queue(q)
#define mt76_queue_is_wed_rx(q) ((q)->data)
#define mt76_queue_is_wed_tx_free(q) ((q)->txfree)
#define mt76_queue_reset(...) ((void)actions.reconfigured++)
#define mt76_dma_reset_tx_queue(m, q) setup_tx()
#define mt76_queue_rx_reset(d, i) setup_rx(i)
#define mt76_tx_status_check(dev, flush) do { \
	WARN_ON(!(flush)); \
	actions.status_flushed++; \
	actions.status_order = ++actions.cleanup_order; \
} while (0)
#define mt76_wcid_cleanup(dev, wcid) do { \
	actions.wcid_cleaned++; \
	actions.wcid_order = ++actions.cleanup_order; \
} while (0)
#define mt76_dma_cleanup(m) ((void)actions.freed++)
#define disable_work_sync(w) cancel_work_sync(w)
#define mt7915_ext_phy(d) ((d)->mt76.phys[MT_BAND1] ? \
	(struct mt7915_phy *)(d)->mt76.phys[MT_BAND1]->priv : NULL)
#define mt7915_unregister_thermal(p) ((void)0)
#define mt7915_mcu_exit(d) ((void)0)
#define mt7986_wmac_disable(d) ((void)0)
#define mt7915_coredump_unregister(d) ((void)0)
#define mt76_free_device(d) ((void)0)
#define mt7915_mcu_exit(d) ((void)0)
#define mt7986_wmac_disable(d) ((void)0)
#define ieee80211_free_hw(hw) do { \
	(void)(hw); \
	if (!actions.napi_joined) actions.unsafe_drain++; \
	actions.reconfigured++; \
	actions.free_hw_order = ++actions.cleanup_order; \
} while (0)
#define mt76_wed_dma_cleanup(m, idle) do { \
	actions.napi_joined++; \
	actions.napi_join_order = ++actions.cleanup_order; \
	if (idle) actions.freed++; else actions.pinned++; } while (0)
#define mt76_worker_disable(w) ((void)actions.parked++)
static bool real_poll, drained;
static atomic_t ran;

static void irq_tasklet(struct tasklet_struct *tasklet)
{
	atomic_inc(&ran);
}

static void __maybe_unused drain_tasklet(struct tasklet_struct *t)
{
	tasklet_kill(t);
	WRITE_ONCE(drained, true);
}

static void disable_napi(struct napi_struct *n)
{
	actions.napi_off++;
	if (real_poll && n == &radio.mt76.napi[0])
		napi_disable(n);
}
#define napi_disable(n) disable_napi(n)
#define tasklet_kill(t) drain_tasklet(t)
#define devm_free_irq(dev, irq, data) ((void)actions.irq_removed++)
/* Full firmware restart, partial recovery and TX-free publication. */
static int fail_firmware, fail_state;
static bool short_fill, txbf_error;

#define mt76_clear(...) ((void)0)
#define dev_is_pci(d) false
#define mt76_txq_schedule_all(...) ((void)0)
#define napi_enable(n) ((void)actions.napi_on++)
#define napi_schedule(n) ((void)0)
#define mt7915_mcu_init_firmware(d) (++actions.firmware <= fail_firmware ? -ENOENT : 0)
#define mt7915_mcu_set_eeprom(d) 0
#define mt7915_mac_init(d) ((void)0)
#define mt7915_init_txpower(p) ((void)0)
#define mt7915_txbf_init(d) (txbf_error ? -EIO : 0)
#define mt7915_run(hw) 0
#define mt76_worker_enable(w) ((void)actions.unparked++)
#define ieee80211_stop_queues(hw) ((void)0)
#define ieee80211_restart_hw(hw) ((void)actions.restarted++)
#define ieee80211_wake_queues(hw) ((void)actions.resumed++)
#define ieee80211_queue_delayed_work(...) ((void)0)
#define cancel_delayed_work_sync(w) ((void)0)
#define mt76_abort_scan(d) ((void)0)
#define mt76_reset_device(d) ((void)0)
#define mt76_wcid_alloc(...) 0
#define mt7915_update_beacons(d) ((void)0)
static bool mt7915_wait_reset_state(struct mt7915_dev *d, int state)
{
	return fail_state != state;
}
#define tasklet_schedule(t) ((void)0)
#define mt76_dma_queue_reset(...) ((void)0)
#define mt76_dma_rx_fill(m, q, direct) ((q)->queued = (q)->ndesc - 1 - short_fill)
#define mtk_wed_device_txfree_ring_setup(...) ((void)actions.txfree++, 0)
#define mtk_wed_device_tx_ring_setup(...) 0
#define mtk_wed_device_rx_ring_setup(...) 0
#define mtk_wed_device_rro_rx_ring_setup(...) ((void)0)
#define mtk_wed_device_msdu_pg_rx_ring_setup(...) ((void)0)
#define mtk_wed_device_ind_rx_ring_setup(...) ((void)0)
enum mt76_mcuq_id { MT_MCUQ_WM, MT_MCUQ_WA, MT_MCUQ_FWDL };
#define MCU_CMD(name) 1
#define mt76_is_mmio(m) true
#define mt76_is_sdio(m) false
#define mt7915_mcu_set_timeout(...) ((void)0)
#define mt76_tx_queue_skb_raw(d, ...) mt76_dma_tx_queue_skb_raw(&(d)->mt76, __VA_ARGS__)
#undef dma_map_single
#define dma_map_single(...) join_mcu()
#define dma_mapping_error(d, addr) ((addr) == 0)
#define mt76_dma_add_buf(d, q, b, n, info, skb, t) record_tx((b), (skb))
#define mt76_dma_kick_queue(d, q) ((void)0)
static int record_tx(struct mt76_queue_buf *buf, struct sk_buff *skb)
{
	WARN_ON(buf->addr != 1);
	consume_skb(skb);
	atomic_inc(&tx_posted);
	return 0;
}
#define MT76_TM_TIMEOUT 1
#define MT_DFS_STATE_UNKNOWN 0
#define mt76_txq_schedule_pending(phy) ((void)0)
#define mt76_has_tx_pending(phy) false
#define mt76_update_survey(phy) ((void)0)
#define mt76_channel_state(phy, c) (&(phy)->dfs_state)
static bool registration_test;
static int fail_worker, fail_register_hw, fail_led;
static struct task_struct worker_task;

#define mt76_wcid_init(wcid, band) ((void)0)
#define mt76_phy_init(phy, hw) 0
#define mt76_init_sband_2g(phy, rates, n) 0
#define mt76_init_sband_5g(phy, rates, n, vht) 0
#define mt76_init_sband_6g(phy, rates, n) 0
#define wiphy_read_of_freq_limits(wiphy) ((void)0)
#define mt76_check_sband(phy, band, idx) ((void)0)
#define mt76_led_init(phy) (fail_led ? -ENOMEM : 0)
#define mt76_led_cleanup(phy) do { \
	if ((phy)->led_enabled) { \
		actions.led_cleaned++; \
		actions.registered_during_cleanup += test_bit(MT76_STATE_REGISTERED, &(phy)->state); \
		actions.led_order = ++actions.cleanup_order; \
	} \
} while (0)
#define ieee80211_register_hw(hw) (++actions.hw_registered, fail_register_hw ? -EIO : 0)
#define ieee80211_unregister_hw(hw) do { \
	(void)(hw); \
	actions.hw_unregistered++; \
	actions.hw_order = ++actions.cleanup_order; \
} while (0)
#define sched_set_fifo_low(task) do { \
	if (task) actions.scheduler++; else actions.sched_null++; \
} while (0)
static struct task_struct *fake_kthread_run(int (*threadfn)(void *),
					     void *data, const char *name, ...)
{
	actions.worker_setup++;
	if (fail_worker)
		return ERR_PTR(-ENOMEM);
	return &worker_task;
}
#undef kthread_run
#define kthread_run(...) fake_kthread_run(__VA_ARGS__)
#define wiphy_name(wiphy) "mt76-test"

#undef WARN_ON
#define WARN_ON(expr) ({ bool __warn = !!(expr); if (__warn) { \
	if (registration_test) actions.warnings++; else WARN_ON_ONCE(__warn); } __warn; })
#include "callers.h"
#undef wait_for_completion_timeout
#undef napi_disable
#undef napi_enable
#undef napi_schedule
#undef tasklet_kill
#undef tasklet_schedule

static void setup(enum failure injection)
{
	unsigned int i;

	memset(&radio, 0, sizeof(radio));
	memset(&actions, 0, sizeof(actions));
	init_completion(&mmio->wed_reset);
	init_completion(&mmio->wed_reset_complete);
	spin_lock_init(&mmio->irq_lock);
	spin_lock_init(&radio.mt76.token_lock);
	mutex_init(&radio.mt76.mutex);
	mutex_init(&radio.mt76.mcu.mutex);
	skb_queue_head_init(&radio.mt76.mcu.res_q);
	init_waitqueue_head(&radio.mt76.mcu.wait);
	idr_init(&radio.mt76.token);
	init_waitqueue_head(&radio.mt76.tx_wait);
	radio.mt76.phy.q_tx[0] = &radio.mt76.q_rx[3];
	mmio->wed_queues = radio.mt76.q_rx;
	wed->wlan.token_start = MT7915_TOKEN_SIZE - MT7915_HW_TOKEN_SIZE;
	radio.mt76.token_size = MT7915_TOKEN_SIZE;
	radio.recovery.hw_init_done = true;
	radio.phy.mt76 = &radio.mphy;
	radio.dbdc_support = true;
	/* Presence marker for the queue-count tests, never dereferenced. */
	radio.mt76.tx_napi.dev = (void *)&radio;
	tasklet_setup(&radio.mt76.irq_tasklet, irq_tasklet);
	INIT_WORK(&radio.reset_work, noop_work);
	INIT_WORK(&radio.dump_work, noop_work);
	INIT_WORK(&radio.init_work, noop_work);
	wed->active = true;
	fault = injection;
	mt76_for_each_q_rx(&radio.mt76, i) {
		struct mt76_queue *q = &radio.mt76.q_rx[i];

		q->data = i < 2;
		q->txfree = i == 2;
		q->ndesc = 512;
		q->queued = 511;
	}
}

static void wlan_worker(struct work_struct *work)
{
#if CANDIDATE
	wlan_result = mt7915_wed_sync(&radio, injected_status);
#else
	mt76_wed_dma_reset(&radio.mt76);
	wlan_result = 0;
#endif
}

static int request(void)
{
	int ret;

	reinit_completion(&entered_wait);
	stale = false;
	rtnl_lock();
	ret = mt7915_mmio_wed_reset(wed);
	ASSERT_RTNL();
	if (!fail_ser && !timeout_fe && ret != -EBUSY)
		WARN_ON(!wait_for_completion_timeout(&entered_wait, HZ));
	if (timeout_wlan)
		flush_work(&worker);
	fe_done(wed);
	rtnl_unlock();
	flush_work(&worker);
	return ret;
}

static int handshake(void)
{
	int stale_count = 0, i;

	setup(NONE);
	for (i = 0; i < 128; i++) {
		fail_ser = true;
		CHECK(request() == -EIO);
		fail_ser = false;
		CHECK(!request() && !wlan_result);
		/* Original reset_complete unconditionally primes the next call. */
		CHECK(stale == !CANDIDATE);
		stale_count += stale;
	}
	pr_info("WED recovery candidate=%d stale completions=%d/128\n",
		CANDIDATE, stale_count);
#if CANDIDATE
	injected_status = -EIO;
	CHECK(request() == -EIO && wlan_result == -EIO);
	injected_status = 0;
	timeout_wlan = true;
	request();
	CHECK(wlan_result == -ETIMEDOUT);
	timeout_wlan = false;
	CHECK(!request() && !wlan_result && !stale);
	timeout_fe = true;
	CHECK(request() == -ETIMEDOUT);
	CHECK(mt7915_wed_sync(&radio, 0) == -ETIMEDOUT);
	CHECK(request() == -EBUSY);
	timeout_fe = false;
	setup(NONE);
	set_bit(MT76_REMOVED, &radio.mphy.state);
	CHECK(request() == -EBUSY);
	clear_bit(MT76_REMOVED, &radio.mphy.state);
	set_bit(MT76_RESET, &radio.mphy.state);
	CHECK(request() == -EBUSY);
	clear_bit(MT76_RESET, &radio.mphy.state);
	radio.recovery.hw_init_done = false;
	CHECK(request() == -EBUSY);
#endif
	return 0;
}

static int flow_result;
static void new_flow(struct work_struct *w)
{
	flow_result = mt76_wed_offload_enable(wed);
}

static int tx_purge(void)
{
	struct mt76_txwi_cache token = {}, *ptr = &token;
	struct mt76_dev *m = &radio.mt76;
	const int count = MT7915_TOKEN_SIZE - MT76_TOKEN_FREE_THR;
	struct work_struct flow;
	int i;

	setup(NONE);
	/* Distinct IDs all use the same inert payload. No TXWI or skb is DMA mapped. */
	for (i = 0; i < count; i++)
		CHECK(mt76_token_consume(m, &ptr) == i);
	CHECK(m->token_count == count && m->phy.q_tx[0]->blocked);
	CHECK(m->wed_token_count == count - wed->wlan.token_start);
	INIT_WORK_ONSTACK(&flow, new_flow);
	schedule_work(&flow);
	/* Observe the actual offload waiter under the waitqueue lock. */
	for (i = 0; i < 500; i++) {
		bool waiting;

		spin_lock_irq(&m->tx_wait.lock);
		waiting = waitqueue_active(&m->tx_wait);
		spin_unlock_irq(&m->tx_wait.lock);
		if (waiting)
			break;
		usleep_range(200, 500);
	}
	mt76_connac2_tx_token_put(m);
	flush_work(&flow);
	destroy_work_on_stack(&flow);
	CHECK(i < 500 && !m->token_count && idr_is_empty(&m->token));
	CHECK(actions.tokens == count && m->token_size == wed->wlan.token_start);
	CHECK(flow_result == !CANDIDATE && m->phy.q_tx[0]->blocked == !CANDIDATE);
	CHECK(m->wed_token_count == (CANDIDATE ? 0 : count - wed->wlan.token_start));
	pr_info("WED bulk TX purge candidate=%d remaining=%u blocked=%d flow timeout=%d\n",
		CANDIDATE, m->wed_token_count, m->phy.q_tx[0]->blocked, flow_result);
	return 0;
}

static int recovery(void)
{
	const int errors[] = { 0, -EHWPOISON, -ETIMEDOUT, -ENODEV, -EINVAL,
			       -ENOMEM, -EIO, -ENOMEM, 0 };
	int force, failure, i;
	struct mt76_txwi_cache token = {}, *ptr = &token;

	for (force = 0; force < 2; force++) {
		for (failure = 0; failure < FAULTS; failure++) {
			int ret;

			setup(failure);
			CHECK(!mt76_token_consume(&radio.mt76, &ptr));
			ret = mt7915_dma_reset(&radio, force);
			CHECK(ret == (CANDIDATE ? errors[failure] : 0));
			if (CANDIDATE) {
				CHECK(!actions.unsafe_drain);
				CHECK(!ret == !!actions.irq_on);
				if (failure == BUSY || failure == WED_RESET)
					CHECK(!actions.cleanup && !actions.reconfigured && !actions.tokens);
				if (failure == BUSY)
					CHECK(!actions.reset);
				if (ret && failure != WED_START)
					CHECK(!actions.start);
			} else {
				CHECK(actions.unsafe_drain && actions.reconfigured);
				idr_destroy(&radio.mt76.token);
			}
			if (!ret && !failure) {
				CHECK(actions.irq_on == (force ? 31 : MT_INT_MCU_CMD));
				for (i = 0; i < 2; i++)
					CHECK(radio.mt76.q_rx[i].queued == 511);
			}
#if CANDIDATE
			if (ret)
				mt7915_wed_stall(&radio, ret);
#endif
			memset(&actions, 0, sizeof(actions));
			mt7915_dma_cleanup(&radio);
			if (CANDIDATE) {
				bool pin = failure == BUSY || failure == DETACH;

				CHECK(actions.irq_removed && !wed->active);
				CHECK(actions.napi_off == (ret ? 0 : 5));
				CHECK(actions.pinned == pin && actions.freed == !pin);
				CHECK(actions.tokens == (!pin &&
					(!force || failure == WED_RESET)));
				if (pin)
					idr_destroy(&radio.mt76.token);
			}
		}
	}
	pr_info("WED recovery candidate=%d checked %u reset and detach cases\n",
		CANDIDATE, 2 * FAULTS);
	return 0;
}

static int restart(void)
{
	unsigned int i;

	for (i = 0; i < 12; i++) {
		bool stalled = CANDIDATE && i >= 10;
		int attempts = i < 10 ? i + 1 : 10;

		setup(NONE);
		fail_firmware = i == 11 ? 0 : i;
		txbf_error = i == 11;
		set_bit(MT76_STATE_RUNNING, &radio.mphy.state);
		radio.recovery.restart = true;
		mt7915_mac_reset_work(&radio.reset_work);
		if (!CANDIDATE && txbf_error)
			attempts = 1; /* original run() overwrites the error */
		CHECK(actions.firmware == attempts);
		CHECK(!mutex_is_locked(&radio.mt76.mutex));
		CHECK(test_bit(MT76_STATE_WED_STALLED, &radio.mphy.state) == stalled);
		CHECK(actions.restarted == !stalled && !!actions.irq_on == !stalled);
		CHECK(actions.napi_off - actions.napi_on == (stalled ? 5 : 0));
		CHECK(actions.parked - actions.unparked == stalled);
		if (stalled)
			CHECK(wed->last_error == (txbf_error ? -EIO : -ENOENT));
	}
	txbf_error = false;
	fail_firmware = 0;
	for (i = MT_MCU_CMD_RESET_DONE; i <= MT_MCU_CMD_NORMAL_STATE; i++) {
		setup(NONE);
		fail_state = i;
		radio.recovery.state = MT_MCU_CMD_STOP_DMA;
		mt7915_mac_reset_work(&radio.reset_work);
		CHECK(!mutex_is_locked(&radio.mt76.mutex));
		CHECK(test_bit(MT76_STATE_WED_STALLED, &radio.mphy.state) == CANDIDATE);
		CHECK(actions.resumed == !CANDIDATE && !!actions.irq_on == !CANDIDATE);
		CHECK(actions.napi_off - actions.napi_on == (CANDIDATE ? 5 : 0));
		CHECK(actions.parked - actions.unparked == CANDIDATE);
	}
	fail_state = 0;
	pr_info("WED worker candidate=%d checked 12 firmware and 3 MCU cases\n", CANDIDATE);
	return 0;
}

static int txfree(void)
{
	struct mt76_queue *q = &radio.mt76.q_rx[2];
	u16 flags = MT_QFLAG_WED | FIELD_PREP(MT_QFLAG_WED_TYPE, MT76_WED_Q_TXFREE);
	int i;

	for (i = 0; i < 4; i++) {
		bool reject;

		setup(NONE);
		q->wed = wed;
		q->flags = flags;
		short_fill = i & 1;
		reject = CANDIDATE && short_fill;
		CHECK(mt76_wed_dma_setup(&radio.mt76, q, i & 2) == (reject ? -ENOMEM : 0));
		CHECK(q->flags == flags && actions.txfree == !reject);
	}
	pr_info("WED TX-free candidate=%d checked 4 publication cases\n", CANDIDATE);
	return 0;
}

/* Pause the real raw MCU send just after the RESET check. A competing
 * reset must either join this sender or start touching the old queues.
 * The diagnostic 6.12 guest is non-RT. Inspect its actual mutex waiters
 * under wait_lock, so the ordering proof doesn't depend on sleep duration.
 */
static int overlap_case;
static bool waited;

static void race_reset(struct work_struct *work)
{
	if (overlap_case == 2)
		mt7915_dma_cleanup(&radio);
	else
		mt7915_mac_reset_work(&radio.reset_work);
}

static int join_mcu(void)
{
	struct mutex *lock = &radio.mt76.mcu.mutex;
	int i;

	lockdep_assert_held(lock);
	schedule_work(&overlap);
	for (i = 0; i < 2000; i++) {
		raw_spin_lock_irq(&lock->wait_lock);
		waited = !list_empty(&lock->wait_list);
		raw_spin_unlock_irq(&lock->wait_lock);
		if (waited || atomic_read(&stop_seen))
			break;
		usleep_range(200, 500);
	}
	WARN_ON(i == 2000 || waited != CANDIDATE ||
		atomic_read(&stop_seen) != !CANDIDATE);
	return 1;
}

static int concurrent_send(void)
{
	static const struct mt76_mcu_ops ops = {
		.mcu_skb_send_msg = mt7915_mcu_send_message,
	};
	unsigned int joined = 0;
	struct mt76_dev *m = &radio.mt76;
	struct mt76_queue *q = &m->q_rx[3];

	INIT_WORK(&overlap, race_reset);
	for (overlap_case = 0; overlap_case < 3; overlap_case++) {
		struct sk_buff *skb = alloc_skb(128, GFP_KERNEL);

		CHECK(skb);
		skb_put_zero(skb, 64);
		setup(NONE);
		m->mcu_ops = &ops;
		m->q_mcu[MT_MCUQ_WM] = q;
		q->queued = 0;
		spin_lock_init(&q->lock);
		radio.recovery.state = MT_MCU_CMD_STOP_DMA;
		radio.recovery.restart = overlap_case == 1;
		atomic_set(&tx_posted, 0);
		atomic_set(&stop_seen, 0);
		CHECK(!mt76_mcu_skb_send_and_get_msg(m, skb, 0, false, NULL));
		flush_work(&overlap);
		CHECK(atomic_read(&tx_posted) == 1 && atomic_read(&stop_seen));
		CHECK(waited == CANDIDATE);
		joined += waited;
		if (CANDIDATE && overlap_case == 2) {
			skb = alloc_skb(128, GFP_KERNEL);
			CHECK(skb);
			CHECK(mt76_mcu_skb_send_and_get_msg(m, skb, 0, false, NULL) == -ENOMEM);
			CHECK(atomic_read(&tx_posted) == 1);
		}
	}
	pr_info("WED MCU joined before stop candidate=%d count=%u/3\n",
		CANDIDATE, joined);
	return 0;
}

static int change_channel(struct mt76_phy *phy)
{
	lockdep_assert_held(&radio.mt76.mutex);
	return test_bit(MT76_MCU_RESET, &radio.mphy.state) ? -EIO : 0;
}

static struct mt76_dev registration_dev;
static struct ieee80211_hw registration_hw, registration_ext_hw;
static struct ieee80211_rate registration_rates[8];
static struct device registration_device;
static struct wiphy registration_wiphy, registration_ext_wiphy;

static int primary_phy_registration_case(void)
{
	struct mt76_dev *dev = &registration_dev;
	struct mt76_phy *phy = &dev->phy;
	struct ieee80211_hw *hw = &registration_hw;
	int ret;

	memset(&actions, 0, sizeof(actions));
	memset(dev, 0, sizeof(*dev));
	memset(hw, 0, sizeof(*hw));
	memset(&registration_device, 0, sizeof(registration_device));
	memset(&registration_wiphy, 0, sizeof(registration_wiphy));
	memset(registration_rates, 0, sizeof(registration_rates));
	dev->hw = hw;
	dev->dev = &registration_device;
	hw->wiphy = &registration_wiphy;
	hw->priv = phy;
	phy->hw = hw;
	phy->dev = dev;
	phy->led_enabled = true;
	dev->phys[MT_BAND0] = phy;
	fail_worker = 0;
	fail_led = 0;
	fail_register_hw = 1;
	registration_test = true;
	ret = mt76_register_phy(phy, true, registration_rates,
				ARRAY_SIZE(registration_rates));
	registration_test = false;
	CHECK(ret == -EIO && actions.hw_registered == 1);
#if CANDIDATE
	CHECK(actions.led_cleaned == 1 && !actions.registered_during_cleanup);
#else
	CHECK(actions.led_cleaned == 0);
#endif
	CHECK(!test_bit(MT76_STATE_REGISTERED, &phy->state));
	CHECK(dev->phys[MT_BAND0] == phy);
	mt76_unregister_phy(phy);
#if CANDIDATE
	CHECK(actions.led_cleaned == 1 && actions.hw_unregistered == 0);
#else
	CHECK(actions.led_cleaned == 0 && actions.hw_unregistered == 0);
#endif
	fail_register_hw = 0;
	pr_info("WED primary PHY registration candidate=%d led cleanup=%d hw unregister=%d\n",
		CANDIDATE, actions.led_cleaned, actions.hw_unregistered);
	return 0;
}

static int secondary_phy_registration_case(void)
{
	struct mt76_dev *dev = &registration_dev;
	struct mt76_phy ext = {
		.dev = dev, .hw = &registration_ext_hw,
		.band_idx = MT_BAND1, .led_enabled = true,
	};
	struct ieee80211_hw *hw = &registration_ext_hw;
	int ret;

	memset(&actions, 0, sizeof(actions));
	memset(dev, 0, sizeof(*dev));
	memset(&registration_hw, 0, sizeof(registration_hw));
	memset(hw, 0, sizeof(*hw));
	memset(&registration_device, 0, sizeof(registration_device));
	memset(&registration_wiphy, 0, sizeof(registration_wiphy));
	memset(&registration_ext_wiphy, 0, sizeof(registration_ext_wiphy));
	memset(registration_rates, 0, sizeof(registration_rates));
	dev->hw = &registration_hw;
	dev->dev = &registration_device;
	registration_hw.wiphy = &registration_wiphy;
	dev->phy.hw = &registration_hw;
	dev->phy.dev = dev;
	dev->phys[MT_BAND0] = &dev->phy;
	hw->priv = &ext;
	hw->wiphy = &registration_ext_wiphy;
	fail_led = 0;
	fail_register_hw = 0;
	registration_test = true;
	ret = mt76_register_phy(&ext, true, registration_rates,
				ARRAY_SIZE(registration_rates));
	registration_test = false;
	CHECK(!ret && actions.hw_registered == 1);
	CHECK(test_bit(MT76_STATE_REGISTERED, &ext.state));
	CHECK(dev->phys[MT_BAND0] == &dev->phy && dev->phys[MT_BAND1] == &ext);
	mt76_unregister_phy(&ext);
	CHECK(actions.led_cleaned == 1 && actions.status_flushed == 1 &&
	      actions.hw_unregistered == 1);
	CHECK(actions.led_order < actions.status_order &&
	      actions.status_order < actions.hw_order);
	CHECK(!dev->phys[MT_BAND1] && dev->phys[MT_BAND0] == &dev->phy);
	pr_info("WED secondary PHY registration candidate=%d published then removed\n",
		CANDIDATE);
	return 0;
}

static int registration_case(int failure)
{
	struct mt76_dev *dev = &registration_dev;
	struct ieee80211_hw *hw = &registration_hw;
	int ret;

	memset(&actions, 0, sizeof(actions));
	memset(dev, 0, sizeof(*dev));
	memset(hw, 0, sizeof(*hw));
	memset(&registration_device, 0, sizeof(registration_device));
	memset(&registration_wiphy, 0, sizeof(registration_wiphy));
	memset(registration_rates, 0, sizeof(registration_rates));
	dev->hw = hw;
	dev->dev = &registration_device;
	hw->wiphy = &registration_wiphy;
	dev->phy.hw = hw;
	dev->phy.dev = dev;
	dev->phy.led_enabled = true;
	fail_worker = failure == 1;
	fail_register_hw = failure == 2;
	registration_test = true;
	ret = mt76_register_device(dev, true, registration_rates,
				   ARRAY_SIZE(registration_rates));
	registration_test = false;
	CHECK(actions.hw_registered == 1);
#if CANDIDATE
	if (failure == 1) {
		CHECK(ret == -ENOMEM && actions.worker_setup == 1);
		CHECK(actions.hw_unregistered == 1 && actions.led_cleaned == 1);
		CHECK(actions.status_flushed == 1 && actions.wcid_cleaned == 1);
		CHECK(actions.led_order < actions.status_order &&
		      actions.status_order < actions.wcid_order &&
		      actions.wcid_order < actions.hw_order);
		CHECK(!actions.registered_during_cleanup);
		CHECK(!test_bit(MT76_STATE_REGISTERED, &dev->phy.state));
		CHECK(!actions.scheduler && !actions.sched_null && actions.warnings == 0);
		mt76_unregister_device(dev);
		CHECK(actions.led_cleaned == 1 && actions.status_flushed == 1 &&
		      actions.wcid_cleaned == 1 && actions.hw_unregistered == 1);
	} else if (failure == 2) {
		CHECK(ret == -EIO && actions.worker_setup == 0);
		CHECK(!actions.hw_unregistered && actions.led_cleaned == 1);
		CHECK(!actions.registered_during_cleanup);
		CHECK(!test_bit(MT76_STATE_REGISTERED, &dev->phy.state));
	} else {
		CHECK(!ret && actions.worker_setup == 1);
		CHECK(!actions.hw_unregistered && !actions.led_cleaned);
		CHECK(test_bit(MT76_STATE_REGISTERED, &dev->phy.state));
		CHECK(actions.scheduler == 1 && !actions.sched_null);
		CHECK(dev->tx_worker.task == &worker_task);
	}
#else
	if (failure == 1) {
		CHECK(!ret && actions.worker_setup == 1);
		CHECK(!actions.hw_unregistered && !actions.led_cleaned);
		CHECK(test_bit(MT76_STATE_REGISTERED, &dev->phy.state));
		CHECK(!actions.scheduler && actions.sched_null == 1 && actions.warnings == 1);
	} else if (failure == 2) {
		CHECK(ret == -EIO && actions.worker_setup == 0);
		CHECK(!actions.hw_unregistered && !actions.led_cleaned);
		CHECK(!test_bit(MT76_STATE_REGISTERED, &dev->phy.state));
	} else {
		CHECK(!ret && actions.worker_setup == 1);
		CHECK(!actions.hw_unregistered && !actions.led_cleaned);
		CHECK(test_bit(MT76_STATE_REGISTERED, &dev->phy.state));
		CHECK(actions.scheduler == 1 && !actions.sched_null);
		CHECK(dev->tx_worker.task == &worker_task);
	}
#endif
	fail_worker = 0;
	fail_register_hw = 0;
	pr_info("WED mt76 register candidate=%d injected=%d ret=%d led cleanup=%d hw unregister=%d scheduler=%d NULL scheduler=%d\n",
		CANDIDATE, failure, ret, actions.led_cleaned,
		actions.hw_unregistered, actions.scheduler, actions.sched_null);
	return 0;
}

static int unregister_phy_lifetime(void)
{
	struct mt76_phy ext = {
		.dev = &radio.mt76, .hw = &registration_hw,
		.band_idx = MT_BAND1, .led_enabled = true,
	};
	struct mt7915_phy priv = { .mt76 = &ext };

	setup(NONE);
	memset(&actions, 0, sizeof(actions));
	memset(&registration_hw, 0, sizeof(registration_hw));
	memset(&registration_wiphy, 0, sizeof(registration_wiphy));
	registration_hw.wiphy = &registration_wiphy;
	set_bit(MT76_STATE_REGISTERED, &ext.state);
	ext.priv = &priv;
	radio.mt76.phys[MT_BAND1] = &ext;
	mt7915_unregister_device(&radio);
	CHECK(!radio.mt76.phys[MT_BAND1]);
	CHECK(actions.reconfigured == 1 && actions.napi_joined == CANDIDATE);
	CHECK(actions.led_cleaned == 1 && actions.status_flushed == 1 &&
	      actions.hw_unregistered == 1);
	CHECK(actions.unsafe_drain == !CANDIDATE);
#if CANDIDATE
	CHECK(actions.napi_join_order &&
	      actions.napi_join_order < actions.free_hw_order);
#else
	CHECK(!actions.napi_join_order && actions.free_hw_order);
#endif
	pr_info("WED secondary PHY freed after NAPI join candidate=%d led=%d hw unregister=%d\n",
		CANDIDATE, actions.led_cleaned, actions.hw_unregistered);
	return 0;
}

static int channel(void)
{
	static const struct mt76_driver_ops drv = { .set_channel = change_channel };
	struct ieee80211_channel chan = { .center_freq = 2412 };
	struct cfg80211_chan_def target = { .chan = &chan };
	struct mt76_dev *m = &radio.mt76;
	struct mt76_phy other = { .dev = m };
	struct mt7915_phy ext = { .mt76 = &other };
	int i, parked, unparked;

	setup(NONE);
	m->phy.dev = m;
	other.priv = &ext;
	m->phys[0] = &m->phy;
	m->phys[1] = &other;
	m->drv = &drv;
	mutex_lock(&m->mutex);
	for (i = 0; i < 2; i++) {
		struct mt76_phy *phy = m->phys[i];

		phy->chandef = target;
		CHECK(!__mt76_set_channel(phy, &target, false));
		mt76_testmode_tx_stop(phy);
	}
	CHECK(actions.parked == 4 && actions.unparked == 4);

	/* The reset worker must wait for an already running channel change
	 * to release the common mutex. Let the old operation clear RESET.
	 */
	overlap_case = 0;
	fail_state = MT_MCU_CMD_RESET_DONE;
	radio.recovery.state = MT_MCU_CMD_STOP_DMA;
	schedule_work(&overlap);
	for (i = 0; i < 2000; i++) {
		bool waiting;

		raw_spin_lock_irq(&m->mutex.wait_lock);
		waiting = !list_empty(&m->mutex.wait_list);
		raw_spin_unlock_irq(&m->mutex.wait_lock);
		if (waiting)
			break;
		usleep_range(200, 500);
	}
	CHECK(i < 2000 && test_bit(MT76_RESET, &other.state));
	CHECK(__mt76_set_channel(&other, &target, false) == -EIO);
	CHECK(!test_bit(MT76_RESET, &other.state));
	mutex_unlock(&m->mutex);
	flush_work(&overlap);
	fail_state = 0;
	mutex_lock(&m->mutex);
	parked = actions.parked;
	unparked = actions.unparked;
	for (i = 0; i < 2; i++) {
		struct mt76_phy *phy = m->phys[i];

		CHECK(test_bit(MT76_RESET, &phy->state) == CANDIDATE);
		CHECK(__mt76_set_channel(phy, &target, false) == (CANDIDATE ? -EIO : 0));
		phy->test.tx_pending = 1;
		phy->test.tx_skb = alloc_skb(64, GFP_KERNEL);
		CHECK(phy->test.tx_skb);
		mt76_testmode_tx_stop(phy);
		CHECK(!phy->test.tx_pending && !phy->test.tx_skb);
		CHECK(test_bit(MT76_RESET, &phy->state) == CANDIDATE);
	}
	mutex_unlock(&m->mutex);
	CHECK(actions.parked - parked == (CANDIDATE ? 0 : 4));
	CHECK(actions.unparked - unparked == (CANDIDATE ? 0 : 4));
	pr_info("WED channel and testmode after timeout candidate=%d unparked=%d/4\n",
		CANDIDATE, actions.unparked - unparked);
	return 0;
}

#if CANDIDATE
static bool late_post;
static DECLARE_COMPLETION(released);

/* Pin poll and teardown to different CPUs. After napi_complete_done()
 * mt7915 re-enables IRQs by scheduling a tasklet. Force this to happen
 * after napi_disable(), at the exact point __netif_napi_del() starts.
 */
static int delayed_rearm(struct napi_struct *n, int budget)
{
	unsigned long deadline = jiffies + 2 * HZ;

	WARN_ON(!napi_complete_done(n, 0));
	complete(&released);
	while (test_bit(NAPI_STATE_LISTED, &n->state)) {
		if (WARN_ON(time_after(jiffies, deadline)))
			break;
		cpu_relax();
	}
	late_post = READ_ONCE(drained);
	tasklet_schedule(&radio.mt76.irq_tasklet);
	return 0;
}

static long poll_teardown(void *unused)
{
	struct napi_struct *n = &radio.mt76.napi[0];
	struct tasklet_struct *t = &radio.mt76.irq_tasklet;
	int i;

	for (i = 0; i < 3; i++) {
		struct net_device *netdev = alloc_netdev_dummy(0);

		CHECK(netdev);
		setup(NONE);
		real_poll = true;
		drained = false;
		late_post = false;
		atomic_set(&ran, 0);
		reinit_completion(&released);
		netdev->threaded = 1;
		netif_napi_add(netdev, n, delayed_rearm);
		CHECK(n->thread && !set_cpus_allowed_ptr(n->thread, cpumask_of(1)));
		napi_enable(n);
		CHECK(napi_schedule(n));
		CHECK(wait_for_completion_timeout(&released, HZ));
		if (!i) {
			/* Negative control. Killing before joining permits a requeue. */
			napi_disable(n);
			drain_tasklet(t);
			netif_napi_del(n);
			tasklet_kill(t);
		} else {
			if (i == 2) {
				napi_disable(n);
				set_bit(MT76_STATE_WED_STALLED, &radio.mphy.state);
			}
			mt7915_dma_cleanup(&radio);
		}
		CHECK(late_post == !i && drained && atomic_read(&ran) == 1);
		CHECK(!n->thread && !test_bit(TASKLET_STATE_SCHED, &t->state));
		real_poll = false;
		free_netdev(netdev);
	}
	pr_info("WED post-complete tasklet late in control only, running and stalled removal drained\n");
	return 0;
}
#endif

static int __init start(void)
{
	INIT_WORK(&worker, wlan_worker);
	CHECK(!handshake());
	CHECK(!tx_purge());
	CHECK(!recovery());
	CHECK(!restart());
	CHECK(!txfree());
	CHECK(!concurrent_send());
	CHECK(!channel());
	CHECK(!unregister_phy_lifetime());
	CHECK(!primary_phy_registration_case());
	CHECK(!secondary_phy_registration_case());
	CHECK(!registration_case(1));
	CHECK(!registration_case(2));
	CHECK(!registration_case(0));
#if CANDIDATE
	CHECK(cpu_online(1) && !work_on_cpu(0, poll_teardown, NULL));
#endif
	CHECK(debug_locks);
	return 0;
}
static void __exit stop(void) {}
module_init(start);
module_exit(stop);
