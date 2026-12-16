// SPDX-License-Identifier: GPL-2.0-only
//! Publish last. Failed probes use the same release path as unbind, without
//! inferring successful registration from a non-NULL allocation.
use crate::{
    Ptr, board::{CLOCKS, Engine, PORTS}, control, hw::{self, checked}, link,
};
use core::ptr::null_mut;

unsafe extern "C" {
    fn fe_os_allocate(pdev: Ptr, out: &mut Ptr, phys: &mut u64) -> i32;
    fn fe_os_sram(eth: Ptr, phys: u64, dedicated: bool) -> i32;
    fn fe_os_set_dma_masks(eth: Ptr) -> i32;
    fn fe_os_syscon(eth: Ptr, id: u32) -> i32;
    fn fe_os_irq_resource(eth: Ptr, id: u32, named: bool) -> i32;
    fn fe_os_irq_number(eth: Ptr, id: u32, irq: i32);
    fn fe_os_clock_acquire(eth: Ptr, id: u32, required: bool) -> i32;
    fn fe_os_next_mac(eth: Ptr, prev: Ptr) -> Ptr;
    fn fe_os_link_node_put(node: Ptr);
    fn fe_os_link_drop_mac(dev: Ptr);
    fn fe_os_napi_alloc(eth: Ptr) -> i32;
    fn fe_os_napi_free(eth: Ptr);
    fn fe_os_irq_claim(eth: Ptr, id: u32) -> i32;
    fn fe_os_irq_drop(eth: Ptr, id: u32);
    fn fe_os_bind_ppe(eth: Ptr, id: u32, offset: u32) -> bool;
    fn fe_os_ppe_owns_table() -> bool;
    fn fe_os_has_table(eth: Ptr, id: u32) -> bool;
    fn fe_os_table_drop(eth: Ptr);
    fn fe_os_publish(eth: Ptr, dev: Ptr) -> i32;
    fn fe_os_driver_data(pdev: Ptr, eth: Ptr);
    fn fe_os_bound(pdev: Ptr) -> Ptr;
    fn fe_os_offer_wed(eth: Ptr, id: u32, offset: u32, phys: u64) -> bool;
    fn fe_os_withdraw_wed(eth: Ptr);
    fn fe_os_stop_work(eth: Ptr);
    fn fe_os_unpublish(dev: Ptr, notifier: bool);
    fn fe_os_forget_mac(eth: Ptr, id: u32);
    fn mtk_eth_offload_init(eth: Ptr, id: u8) -> i32;
    fn mtk_ppe_deinit(eth: Ptr);
}

#[derive(Default)]
struct Acquired {
    pcs: bool,
    napi: bool,
    irqs: u8,
    mdio: bool,
    table: bool,
    supplier: bool,
}

const SHARED: u32 = 0;
const TX: u32 = 1;
const RX: u32 = 2;
const MISSING: i32 = -6;

// The named pair is atomic. Never turn -EPROBE_DEFER into a legacy lookup,
// or return the valid TX number as a successful probe when RX is missing.
fn irqs(shared: bool, mut fetch: impl FnMut(u32, bool) -> i32) -> Result<[i32; 3], i32> {
    let tx = fetch(TX, true);
    let rx = fetch(RX, true);
    if tx >= 0 && rx >= 0 {
        return Ok([if shared { tx } else { 0 }, tx, rx]);
    }
    for value in [tx, rx] {
        if value < 0 && value != MISSING { return Err(value); }
    }
    if tx != MISSING || rx != MISSING { return Err(MISSING); }
    let first = fetch(SHARED, false);
    checked(first)?;
    if shared { return Ok([first; 3]); }
    let tx = fetch(TX, false);
    checked(tx)?;
    let rx = fetch(RX, false);
    checked(rx)?;
    Ok([first, tx, rx])
}

fn irq_mask(shared: bool) -> u8 {
    if shared { 1 << SHARED } else { (1 << TX) | (1 << RX) }
}

fn acquire(e: &Engine<'_>, phys: u64, own: &mut Acquired) -> Result<(), i32> {
    let b = e.soc;
    let raw = e.raw;
    // SAFETY: private platform instance, not yet published. Linux devres
    // manages clocks/maps; the ledger covers everything with manual release.
    unsafe {
        if b.sram() { checked(fe_os_sram(raw, phys, b.version >= 3))?; }
        if b.dma36() { checked(fe_os_set_dma_masks(raw))?; }
        if !b.legacy() { checked(fe_os_syscon(raw, 0))?; }
        if b.infra() { checked(fe_os_syscon(raw, 1))?; }
        if hw::fe_os_coherent(raw) { checked(fe_os_syscon(raw, 3))?; }
        if b.sgmii() && b.version < 3 {
            checked(link::mtk_sgmii_init(raw))?;
            own.pcs = true;
        }
        if b.pinctrl { checked(fe_os_syscon(raw, 2))?; }

        let resources = irqs(b.shared_irq(), |i, by_name| fe_os_irq_resource(raw, i, by_name))?;
        for (i, irq) in resources.into_iter().enumerate() {
            fe_os_irq_number(raw, i as u32, irq);
        }
        for i in 0..CLOCKS {
            checked(fe_os_clock_acquire(raw, i, b.clocks & (1 << i) != 0))?;
        }
        hw::activate(e)?;

        let mut node = fe_os_next_mac(raw, null_mut());
        while !node.is_null() {
            let rc = link::mtk_add_mac(raw, node);
            if rc < 0 {
                fe_os_link_node_put(node);
                return Err(rc);
            }
            node = fe_os_next_mac(raw, node); // drops the previous OF reference
        }
        for defer_only in [true, false] {
            for (id, _) in e.ports() {
                checked(link::mtk_mac_assign_address(raw, id as i32, defer_only))?;
            }
        }

        // Even a pending IRQ or an immediate ndo_open from userspace must
        // find both NAPI instances fully initialized.
        checked(fe_os_napi_alloc(raw))?;
        own.napi = true;
        for i in SHARED..=RX {
            if irq_mask(b.shared_irq()) & (1 << i) != 0 {
                checked(fe_os_irq_claim(raw, i))?;
                own.irqs |= 1 << i;
            }
        }
        if !b.legacy() {
            checked(link::mtk_mdio_init(raw))?;
            own.mdio = true;
        }
        if b.offload != 0 {
            let per_ppe = fe_os_ppe_owns_table();
            for (id, offset) in [0, 0x400, 0xc00].into_iter().enumerate().take(b.ppes as usize) {
                if !fe_os_bind_ppe(raw, id as u32, e.regs.ppe_base + offset) {
                    return Err(-12);
                }
                // The original C backend owns ONE rhashtable per eth,
                // whereas #127 validates an independent owner on each PPE.
                if per_ppe || !own.table {
                    checked(mtk_eth_offload_init(raw, id as u8))?;
                    own.table = !per_ppe && fe_os_has_table(raw, id as u32);
                }
            }
        }
        for (_, dev) in e.ports() {
            checked(fe_os_publish(raw, dev))?;
        }
    }
    Ok(())
}

fn unwind(e: &Engine<'_>, own: Acquired) {
    // SAFETY: exclusive provider removal. Disable work outside RTNL, then
    // let Linux close registered ports while all dependencies are still up.
    // No netdev is freed before the final IRQ and NAPI user is gone.
    unsafe {
        fe_os_stop_work(e.raw);
        for (_, dev) in e.ports() { fe_os_unpublish(dev, e.soc.qdma()); }
        for i in (SHARED..=RX).rev() {
            if own.irqs & (1 << i) != 0 { fe_os_irq_drop(e.raw, i); }
        }
        if own.mdio { link::mtk_mdio_cleanup(e.raw); }
        // Both the FE and PPE stop witnesses must be obtained while the
        // PPE still accepts stop requests. A failed reset or retry is a
        // quarantine, not permission for devres to recycle live tables.
        let idle = control::reap(e) || (hw::cold_reset(e).is_ok() && control::reap(e));
        // #127 may still need the WED provider to return a flow reservation.
        if e.ppes().next().is_some() { mtk_ppe_deinit(e.raw); }
        if own.supplier { fe_os_withdraw_wed(e.raw); }
        if own.table { fe_os_table_drop(e.raw); }
        if own.napi { fe_os_napi_free(e.raw); }
        for (i, dev) in e.ports() {
            fe_os_forget_mac(e.raw, i);
            fe_os_link_drop_mac(dev);
        }
        for id in 0..7 { control::fe_os_dsa_release(e.raw, id); }
        if own.pcs { link::mtk_sgmii_destroy(e.raw); }
        hw::shutdown(e);
        control::fe_os_domain_put(e.raw, idle);
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_probe(pdev: Ptr) -> i32 {
    let mut raw = null_mut();
    let mut phys = 0;
    // SAFETY: platform core pins pdev until unbind, including all devres.
    // allocate() initializes work items and maps the register resource.
    unsafe {
        let rc = fe_os_allocate(pdev, &mut raw, &mut phys);
        if rc != 0 { return rc; }
        let e = Engine::borrow(raw);
        let mut own = Acquired::default();
        if let Err(rc) = acquire(&e, phys, &mut own) {
            unwind(&e, own);
            return rc;
        }
        fe_os_driver_data(pdev, raw);
        if e.soc.offload != 0 {
            for (id, offset) in e.regs.wdma.iter().copied().enumerate() {
                let address = if e.soc.version >= 2 { phys + u64::from(offset) } else { 0 };
                if !fe_os_offer_wed(raw, id as u32, offset, address) { break; }
            }
        }
        hw::fe_os_monitor_start(raw);
    }
    0
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_remove(pdev: Ptr) {
    // SAFETY: remove follows successful probe only. All selected resources
    // are live; derive their set instead of retaining a second runtime copy.
    unsafe {
        let e = Engine::borrow(fe_os_bound(pdev));
        let b = e.soc;
        let table = !fe_os_ppe_owns_table() && (0..PORTS).any(|i| fe_os_has_table(e.raw, i));
        let own = Acquired {
            pcs: b.sgmii() && b.version < 3,
            napi: true,
            irqs: irq_mask(b.shared_irq()),
            mdio: !b.legacy(),
            table,
            supplier: b.offload != 0,
        };
        unwind(&e, own);
        fe_os_driver_data(pdev, null_mut());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn irqs_do_not_mix_named_and_legacy_resources() {
        for tx in [-517, -22, MISSING, 13] {
            for rx in [-517, -22, MISSING, 14] {
                let mut legacy = 0;
                let got = irqs(false, |i, named| {
                    if named { if i == TX { tx } else { rx } }
                    else { legacy += 1; i as i32 + 7 }
                });
                match (tx, rx) {
                    (MISSING, MISSING) => assert_eq!(got, Ok([7, 8, 9])),
                    (13, 14) => assert_eq!(got, Ok([0, 13, 14])),
                    _ => assert!(got.is_err()),
                }
                assert_eq!(legacy, if tx == MISSING && rx == MISSING { 3 } else { 0 });
            }
        }
        assert_eq!(irqs(true, |_, named| if named { MISSING } else { 9 }), Ok([9; 3]));
        assert_eq!(irqs(false, |i, named| if named { MISSING } else if i == RX { -517 } else { 9 }), Err(-517));
    }
}
