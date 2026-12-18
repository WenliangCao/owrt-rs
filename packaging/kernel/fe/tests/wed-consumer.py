#!/usr/bin/env python3
"""Compile the actual patched lifecycle functions against small Linux doubles."""
from pathlib import Path
import re
import sys

source = Path(sys.argv[1]).read_text()
ordered = "static DEFINE_MUTEX(fe_wed_binding);" in source
if ordered:
    print("#define TEST_WED_ORDER 1")

def fn(name):
    m = re.search(r"^(?:(?:int|void) )?" + name + r"\((?=[^;{}]*\{)", source, re.M)
    if m is None:
        raise ValueError(f"{name} missing")
    return source[m.start():source.index("\n}", m.end()) + 2]

add = fn("mtk_wed_add_hw")
assert add.index("mutex_lock(&hw_lock)") < add.index("hw_list[index] = hw;")
assert add.index("hw_list[index] = hw;") < add.index("rcu_assign_pointer(mtk_soc_wed_ops, &wed_ops)")

print(r"""
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#define ARRAY_SIZE(x) (sizeof(x) / sizeof((x)[0]))
#define READ_ONCE(x) (x)
#define WRITE_ONCE(x, v) ((x) = (v))
#define RCU_LOCKDEP_WARN(test, ...) assert(!(test))
#define WARN_ON(test) (!!(test))
#define __releases(x)
#define DL_FLAG_AUTOREMOVE_CONSUMER 2
#define DL_DEV_UNBINDING 3
#define MTK_WED_BUS_PCIE 1
#define MTK_WED_BUS_AXI 2
#define DMA_BIT_MASK(bits) ((1ULL << (bits)) - 1)
#define rcu_access_pointer(p) (p)
#define rcu_assign_pointer(p, v) ((p) = (v))
#define THIS_MODULE NULL
struct device { struct { unsigned status; } links; void *of_node; };
struct bus { int domain; };
struct pci_dev { struct device dev; struct bus *bus; };
struct platform_device { struct device dev; };
struct mtk_eth { struct device *dev, *dma_dev; };
struct mtk_wed_device;
struct mtk_wed_hw {
    struct mtk_wed_device *wed_dev;
    struct mtk_eth *eth;
    struct device *dev;
    void *debugfs_dir, *node, *hifsys;
    int index, version, irq, pcie_base, num_flows;
};
struct mtk_wed_device {
    struct mtk_wed_hw *hw;
    struct device *dev;
    struct {
        unsigned bus_type;
        struct pci_dev *pci_dev;
        struct platform_device *platform_dev;
        int (*reset)(struct mtk_wed_device *);
        void (*reset_complete)(struct mtk_wed_device *);
        int (*offload_enable)(struct mtk_wed_device *);
        void (*offload_disable)(struct mtk_wed_device *);
    } wlan;
    int irq, wdma_idx, version, rev_id;
};
static struct mtk_wed_hw *hw_list[3];
static struct mtk_wed_hw hw, next_hw;
static unsigned long hw_epoch;
static const void *mtk_soc_wed_ops;
static struct mtk_eth eth;
static struct platform_device radio;
static struct device supplier, dma_device;
static bool locked, rcu, delayed_rebind, close_on_lock, link_refused, begin_unbind;
static unsigned pins, links, removed, synced, freed, flow_off;
#ifdef TEST_WED_ORDER
static int fe_wed_binding;
static bool binding_locked, coherent;
static unsigned domain_changes, reset_calls, complete_calls;
static struct mtk_wed_hw *fe_wed_transition;
#define lockdep_assert_held(lock) assert((lock) == &hw_lock ? locked : binding_locked)
#endif
static int hw_lock;
int mtk_wed_flow_add(int index);
""")

print(r"""
static void mutex_lock(int *lock)
{
#ifdef TEST_WED_ORDER
    if (lock == &fe_wed_binding) {
        assert(!locked && !binding_locked);
        binding_locked = true;
        return;
    }
#endif
    assert(lock == &hw_lock && !locked);
    if (close_on_lock) {
        close_on_lock = false;
        hw_list[0] = NULL;
    }
    locked = true;
}
static void mutex_unlock(int *lock)
{
#ifdef TEST_WED_ORDER
    if (lock == &fe_wed_binding) {
        assert(!locked && binding_locked);
        binding_locked = false;
        return;
    }
#endif
    assert(lock == &hw_lock && locked);
    locked = false;
}
static bool rcu_read_lock_held(void) { return rcu; }
static void rcu_read_unlock(void)
{
    assert(rcu);
    rcu = false;
    if (delayed_rebind) {
        // Old reader has left RCU but not entered hw_lock.
        hw_epoch += 2;
        hw_list[0] = &next_hw;
    }
}
static void synchronize_rcu(void) { assert(!locked); synced++; }
static bool try_module_get(void *opaque) { (void)opaque; ++pins; return true; }
static void module_put(void *opaque) { (void)opaque; assert(pins); --pins; }
static int pci_domain_nr(struct bus *b) { return b->domain; }
static bool mtk_wed_is_v1(struct mtk_wed_hw *h) { return h->version == 1; }
static bool device_link_add(struct device *consumer, struct device *provider, unsigned flags)
{
    assert(consumer == &radio.dev && provider == &supplier && locked);
    assert(flags == DL_FLAG_AUTOREMOVE_CONSUMER);
    assert(hw.wed_dev); // Slot reserved, but WLAN hardware is not visible yet.
    assert(!hw.wed_dev->hw);
    ++links;
    if (begin_unbind) provider->links.status = DL_DEV_UNBINDING;
    return !link_refused;
}
#define dev_info(dev, ...) (void)(dev)
#define dev_err(dev, ...) (void)(dev)
#define regmap_update_bits(map, reg, mask, val) ((void)(map))
#define BIT(x) (1u << (x))
#define HIFSYS_DMA_AG_MAP 0
#define MTK_WED_REV_ID 0
static int mtk_wed_get_pcie_base(struct mtk_wed_device *dev) { (void)dev; return 0; }
static int dma_set_mask_and_coherent(struct device *dev, uint64_t mask)
    { assert(dev == &dma_device && mask == 0xffffffffu); return 0; }
static bool of_dma_is_coherent(void *node)
{
    (void)node;
#ifdef TEST_WED_ORDER
    return coherent;
#else
    return false;
#endif
}
static void mtk_eth_set_dma_device(struct mtk_eth *e, struct device *dev)
{
#ifdef TEST_WED_ORDER
    assert(binding_locked && !locked && fe_wed_transition == &hw);
    assert(mtk_wed_flow_add(0) == -ENODEV);
    domain_changes++;
#endif
    e->dma_dev = dev;
}
static int mtk_wed_tx_buffer_alloc(struct mtk_wed_device *dev) { assert(dev->hw); return 0; }
static int mtk_wed_amsdu_buffer_alloc(struct mtk_wed_device *dev) { assert(dev->hw); return 0; }
static bool mtk_wed_get_rx_capa(struct mtk_wed_device *dev) { return dev->version == 2; }
static int mtk_wed_rro_alloc(struct mtk_wed_device *dev) { assert(dev->hw); return 0; }
static void mtk_wed_hw_init_early(struct mtk_wed_device *dev) { assert(dev->hw); }
static int wed_r32(struct mtk_wed_device *dev, int u32_unused)
    { (void)u32_unused; assert(dev->hw); return 42; }
static int mtk_wed_wo_init(struct mtk_wed_hw *h) { assert(h->wed_dev); return 0; }
static void __mtk_wed_detach(struct mtk_wed_device *dev)
    { dev->hw->wed_dev = NULL; dev->hw = NULL; module_put(NULL); }
static void mtk_wed_set_ext_int(struct mtk_wed_device *dev, bool enabled)
    { assert(dev->hw && enabled); }
static void debugfs_remove(void *dir)
{
    assert(dir == &hw && !locked && synced && !mtk_soc_wed_ops);
    for (unsigned i = 0; i < ARRAY_SIZE(hw_list); ++i) assert(!hw_list[i]);
    assert(mtk_wed_flow_add(0) == -ENODEV);
    removed++;
}
static void put_device(struct device *dev) { assert(dev == &dma_device && removed && !locked); }
static void of_node_put(void *node) { assert(node == &hw && removed && !locked); }
static void kfree(void *p) { assert(p == &hw && removed && !locked); freed++; }
""")

if ordered:
    for name in ("fe_wed_bind_lock", "fe_wed_bind_unlock", "mtk_wed_fe_reset",
                 "mtk_wed_fe_reset_complete", "fe_wed_set_dma_device"):
        print(("static void\n" if name == "fe_wed_set_dma_device" else "") + fn(name))

for name, prefix in (
    ("mtk_wed_assign", "static struct mtk_wed_hw *\n"),
    ("mtk_wed_attach", "static int\n"),
    ("mtk_wed_flow_add", ""),
    ("mtk_wed_flow_remove", ""),
    ("mtk_wed_exit", ""),
):
    print(prefix + fn(name))

print(r"""
static void setup(void)
{
    hw = (struct mtk_wed_hw){ .eth = &eth, .dev = &dma_device, .version = 2,
                              .debugfs_dir = &hw, .node = &hw };
    next_hw = hw;
    eth.dev = &supplier;
    eth.dma_dev = &supplier;
    for (unsigned i = 0; i < ARRAY_SIZE(hw_list); ++i) hw_list[i] = NULL;
    hw_list[0] = &hw;
    supplier.links.status = 0;
    hw_epoch++;
    mtk_soc_wed_ops = &hw;
    assert(!locked && !pins);
    rcu = true;
    delayed_rebind = close_on_lock = link_refused = begin_unbind = false;
    links = synced = removed = freed = flow_off = 0;
#ifdef TEST_WED_ORDER
    assert(!binding_locked && !fe_wed_transition);
    domain_changes = reset_calls = complete_calls = 0;
    coherent = false;
#endif
}
static void offload_disable(struct mtk_wed_device *dev) { assert(dev->hw); flow_off++; }
static struct mtk_wed_device consumer(void)
{
    return (struct mtk_wed_device){ .wlan = {
        .bus_type = MTK_WED_BUS_AXI, .platform_dev = &radio,
        .offload_disable = offload_disable
    }};
}
#ifdef TEST_WED_ORDER
static int reset_callback(struct mtk_wed_device *dev)
{
    assert(dev->hw == &hw && binding_locked && !locked);
    assert(mtk_wed_flow_add(0) == 0); // RTNL holder can get the registry.
    reset_calls++;
    return 0;
}
static void reset_complete_callback(struct mtk_wed_device *dev)
{
    assert(dev->hw == &hw && binding_locked && !locked);
    assert(mtk_wed_flow_add(0) == 0);
    complete_calls++;
}
#endif
int main(void)
{
    struct mtk_wed_device dev;
    setup();
    dev = consumer();
    assert(mtk_wed_attach(&dev) == 0);
    assert(dev.hw == &hw && hw.wed_dev == &dev && links == 1 && pins == 1);
    __mtk_wed_detach(&dev);
    mtk_wed_exit();
    assert(synced == 1 && removed == 1 && freed == 1);
    puts("attach → driver-core detach → registry removal");

    setup();
    dev = consumer();
    link_refused = true;
    assert(mtk_wed_attach(&dev) == -ENODEV);
    assert(!hw.wed_dev && !dev.hw && !pins && links == 1);
    puts("failed device link returns the reserve and module pin");

    setup();
    dev = consumer();
    begin_unbind = true;
    assert(mtk_wed_attach(&dev) == -ENODEV);
    assert(!hw.wed_dev && !dev.hw && !pins && links == 1);
    puts("late device link during supplier unbind");

    setup();
    dev = consumer();
    delayed_rebind = true;
    assert(mtk_wed_attach(&dev) == -ENODEV);
    assert(!hw.wed_dev && !next_hw.wed_dev && !dev.hw && !links && !pins);
    puts("old callback held between RCU and registry lock cannot bind new provider");

    setup();
    dev = consumer();
    assert(mtk_wed_attach(&dev) == 0);
    hw.num_flows = 1;
    close_on_lock = true;
    mtk_wed_flow_remove(0);
    assert(hw.num_flows == 1 && flow_off == 0);
    hw_list[0] = &hw;
    close_on_lock = true;
    assert(mtk_wed_flow_add(0) == -ENODEV);
    assert(mtk_wed_flow_add(-1) == -ENODEV && mtk_wed_flow_add(3) == -ENODEV);
    mtk_wed_flow_remove(-1);
    mtk_wed_flow_remove(3);
    __mtk_wed_detach(&dev);
    puts("flow APIs resolve their slot after lock and reject out-of-range indices");

    setup();
    dev = consumer();
    assert(mtk_wed_attach(&dev) == 0);
    mtk_wed_exit();
    assert(synced == 1 && removed == 1 && freed == 0);
    __mtk_wed_detach(&dev); // Diagnostic invariant violation, not legal core sequence.
    puts("unexpected attached slot is not immediately freed");
#ifdef TEST_WED_ORDER
    setup();
    dev = consumer();
    coherent = true;
    dev.wlan.reset = reset_callback;
    dev.wlan.reset_complete = reset_complete_callback;
    assert(mtk_wed_attach(&dev) == 0 && domain_changes == 1 && !fe_wed_transition);
    assert(eth.dma_dev == &dma_device && !binding_locked && !locked);
    fe_wed_bind_lock(); // The FE caller takes this before RTNL.
    mtk_wed_fe_reset();
    mtk_wed_fe_reset_complete();
    fe_wed_bind_unlock();
    assert(reset_calls == 1 && complete_calls == 1 && !binding_locked && !locked);
    __mtk_wed_detach(&dev);
    mtk_wed_exit();
    puts("DMA handoff suppresses the transition slot, and reset callbacks permit RTNL-held flow lookup");
#endif
}
""")
