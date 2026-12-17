// SPDX-License-Identifier: GPL-2.0-only
//! RTNL-serialized port transitions. The set of MACs whose open *succeeded*
//! is the single source of truth for shared DMA, including failed restarts.
use crate::{
    Ptr, board::{Engine, PORTS, ETH_OVERHEAD, fe_os_mac, fe_os_hw, fe_os_mtu},
    dma, irq, link,
};
use core::ptr::null_mut;

unsafe extern "C" {
    fn fe_os_active(eth: Ptr) -> u8;
    fn fe_os_set_active(eth: Ptr, mask: u8);
    fn fe_os_retained(eth: Ptr) -> bool;
    fn fe_os_retain(eth: Ptr, retain: bool);
    fn fe_os_recovery_failed(eth: Ptr) -> bool;
    fn fe_os_control_reset(eth: Ptr);
    fn fe_os_ppe_pending(eth: Ptr) -> bool;
    fn fe_os_ppe_pending_set(eth: Ptr, pending: bool);
    fn fe_os_mac_id(mac: Ptr) -> u32;
    fn fe_os_set_ppe(dev: Ptr, index: u8);
    fn fe_os_can_forward(eth: Ptr, index: u32) -> bool;
    fn fe_os_dsa(dev: Ptr) -> bool;
    fn fe_os_dsa_slot(eth: Ptr, i: u32) -> i32;
    pub(crate) fn fe_os_dsa_release(eth: Ptr, i: u32);
    fn fe_os_phy_power(mac: Ptr, on: bool) -> i32;
    fn fe_os_phy_connect(dev: Ptr, mac: Ptr) -> i32;
    fn fe_os_link_handle(mac: Ptr) -> Ptr;
    fn fe_os_queues(dev: Ptr, start: bool);
    fn fe_os_xdp_attached(eth: Ptr) -> bool;
    fn fe_os_xdp_ready(eth: Ptr) -> bool;
    fn fe_os_xdp_exchange(mac: Ptr, prog: Ptr) -> Ptr;
    fn fe_os_xdp_request(bpf: Ptr, prog: &mut Ptr) -> bool;
    fn fe_os_xdp_limit() -> u32;
    fn fe_os_hwlro(eth: Ptr) -> bool;
    fn fe_os_xdp_reject(bpf: Ptr, lro: bool);
    fn fe_os_invalid_mtu(dev: Ptr);
    fn fe_os_set_mtu(dev: Ptr, mtu: i32);
    fn fe_os_failed_restart(eth: Ptr, dev: Ptr);
    fn fe_os_up(dev: Ptr) -> bool;
    fn fe_os_close_bundle(eth: Ptr, mask: u8);
    fn fe_os_domain_request(eth: Ptr, target: Ptr);
    fn fe_os_domain_commit(eth: Ptr);
    pub(crate) fn fe_os_domain_put(eth: Ptr, idle: bool);
    fn phylink_start(pl: Ptr);
    fn phylink_stop(pl: Ptr);
    fn phylink_disconnect_phy(pl: Ptr);
    fn bpf_prog_put(prog: Ptr);
    fn mtk_ppe_update_mtu(ppe: Ptr, mtu: i32);
    fn mtk_ppe_start(ppe: Ptr);
    fn mtk_ppe_stop(ppe: Ptr) -> i32;
    pub(crate) fn rtnl_lock();
    pub(crate) fn rtnl_unlock();
    fn dev_close(dev: Ptr);
    fn dev_open(dev: Ptr, extack: Ptr) -> i32;
}

fn port_index(id: u32, count: u8) -> u32 {
    if id < count as u32 && id < PORTS { id } else { 0 }
}

fn program_gdm(e: &Engine<'_>, id: u32, route: u32, dsa: bool) {
    if e.soc.legacy() { return; }
    let reg = match id { 0 => 0x500, 1 => 0x1500, 2 => 0x540, _ => return };
    let checksum = 7 << 20;
    let tag = if dsa { 1 << 24 } else { 0 };
    e.update(reg, 0xffff, checksum | tag | route);
}

fn max_mtu(e: &Engine<'_>) -> u32 {
    e.ports().fold(1500, |mtu, (_, dev)| {
        // SAFETY: all ports have stable lifetime and MTU under RTNL.
        mtu.max(unsafe { fe_os_mtu(dev) })
    })
}

fn notify_mtu(e: &Engine<'_>) {
    let mtu = max_mtu(e);
    for ppe in e.ppes() {
        // SAFETY: only non-null PPE instances owned by this device.
        unsafe { mtk_ppe_update_mtu(ppe, mtu as i32) }
    }
}

fn forward(e: &Engine<'_>) {
    // SAFETY: first DMA start, no NAPI yet, all ports and PPE live under RTNL.
    unsafe {
        for ppe in e.ppes() { mtk_ppe_start(ppe); }
        for (id, dev) in e.ports() {
            let index = port_index(id, e.soc.ppes);
            fe_os_set_ppe(dev, index as u8);
            let route = if e.soc.offload != 0 && fe_os_can_forward(e.raw, index) {
                e.regs.to_ppe.get(index as usize).copied().unwrap_or(0)
            } else {
                0 // software via PDMA when the selected PPE failed to start.
            };
            program_gdm(e, id, route, fe_os_dsa(dev));
        }
    }
    notify_mtu(e);
    irq::start(e);
}

fn quiesce(e: &Engine<'_>) -> bool {
    // SAFETY: no active pollers or software producers. Never short circuit
    // PDMA stop when QDMA is still busy. Only a positive idle result from
    // *both* authorizes teardown and a DMA device change.
    unsafe {
        let q = !e.soc.qdma() || dma::mtk_stop_dma(e.raw, e.regs.qdma_global);
        let p = dma::mtk_stop_dma(e.raw, e.regs.pdma_global);
        if p && q {
            dma::mtk_dma_free(e.raw);
            fe_os_retain(e.raw, false);
            fe_os_domain_commit(e.raw);
            true
        } else {
            fe_os_retain(e.raw, true);
            false
        }
    }
}

fn stop_offload(e: &Engine<'_>) -> bool {
    let mut idle = true;
    // SAFETY: last close or exclusive recovery, every PPE is still live.
    // Do not short-circuit: even a failed PPE0 must not leave PPE1 running.
    unsafe {
        for ppe in e.ppes() { idle &= mtk_ppe_stop(ppe) == 0; }
        fe_os_ppe_pending_set(e.raw, !idle);
    }
    idle
}

pub(crate) fn reap(e: &Engine<'_>) -> bool {
    // SAFETY: no CPU producer is admitted. The DMA-idle and PPE-idle
    // witnesses are independent, including when a hardware reset failed.
    unsafe {
        let rings = !fe_os_retained(e.raw) || quiesce(e);
        let tables = !fe_os_ppe_pending(e.raw) || stop_offload(e);
        rings && tables
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_open(dev: Ptr) -> i32 {
    // SAFETY: Linux holds RTNL; phylink, DMA state, and the set of sibling
    // ports are pinned for this entire transition. No failed open is marked.
    unsafe {
        let e = Engine::borrow(fe_os_hw(dev));
        let mac = fe_os_mac(dev);
        let id = fe_os_mac_id(mac);
        if id >= PORTS { return -22; }
        let active = fe_os_active(e.raw);
        if active & (1 << id) != 0 { return 0; }
        if fe_os_recovery_failed(e.raw) {
            // WED bind precedes RTNL. Queue a retry; never synchronously
            // take the binding mutex or enable DMA from this open.
            fe_os_control_reset(e.raw);
            return -5;
        }
        if active == 0 && !reap(&e) { return -16; }
        let metadata = e.soc.version == 1 && link::mtk_uses_dsa(dev) && !fe_os_xdp_attached(e.raw);
        if metadata {
            for i in 0..7 {
                let rc = fe_os_dsa_slot(e.raw, i);
                if rc != 0 { return rc; }
            }
        }
        let rc = fe_os_phy_power(mac, true);
        if rc != 0 { return rc; }
        let rc = fe_os_phy_connect(dev, mac);
        if rc != 0 {
            fe_os_phy_power(mac, false);
            return rc;
        }
        let pl = fe_os_link_handle(mac);
        if active == 0 {
            let rc = dma::mtk_start_dma(e.raw);
            if rc != 0 {
                phylink_disconnect_phy(pl);
                fe_os_phy_power(mac, false);
                return rc;
            }
            forward(&e);
        }
        fe_os_set_active(e.raw, active | (1 << id));
        phylink_start(pl);
        fe_os_queues(dev, true);
        if e.soc.version == 1 && !metadata {
            e.update(0x400, 1, 0); // any non-DSA MAC disables hardware untagging
            e.write(0x404, 0);
        }
    }
    0
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_stop(dev: Ptr) -> i32 {
    // SAFETY: Linux close or an internal reset/XDP transaction under RTNL.
    // Failed restarts can result in a second ndo_stop: never double-disable.
    unsafe {
        let e = Engine::borrow(fe_os_hw(dev));
        let mac = fe_os_mac(dev);
        let id = fe_os_mac_id(mac);
        let active = fe_os_active(e.raw);
        if id >= PORTS || active & (1 << id) == 0 { return 0; }
        let pl = fe_os_link_handle(mac);
        phylink_stop(pl);
        // Withdraw admission first. A concurrent wake must either finish
        // under page_lock before this edge or skip this closing netdev.
        // Never hold page_lock across netif_tx_disable's queue locks.
        let remaining = active & !(1 << id);
        fe_os_set_active(e.raw, remaining);
        fe_os_queues(dev, false);
        phylink_disconnect_phy(pl);
        if remaining == 0 {
            for id in 0..PORTS { program_gdm(&e, id, 0x7777, false); }
            irq::stop(&e);
            let rings = quiesce(&e);
            let tables = stop_offload(&e);
            if !rings || !tables { fe_os_control_reset(e.raw); }
        }
        fe_os_phy_power(mac, false);
    }
    0
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_uninit(dev: Ptr) {
    // SAFETY: unregister is serialized by RTNL. Do not mask an active sibling.
    unsafe {
        let e = Engine::borrow(fe_os_hw(dev));
        // ndo_stop paired every successful PHY connection. A failed
        // open disconnected its own PHY. Never disconnect twice.
        let old = fe_os_xdp_exchange(fe_os_mac(dev), null_mut());
        if !old.is_null() { bpf_prog_put(old); }
        if fe_os_active(e.raw) == 0 { irq::mask_all(&e); }
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_change_mtu(dev: Ptr, mtu: i32) -> i32 {
    // SAFETY: validated Linux MTU, active phylink under RTNL.
    unsafe {
        let e = Engine::borrow(fe_os_hw(dev));
        if mtu <= 0 { return -22; }
        let length = mtu as u32 + ETH_OVERHEAD;
        if fe_os_xdp_attached(e.raw) && length > fe_os_xdp_limit() {
            fe_os_invalid_mtu(dev);
            return -22;
        }
        link::mtk_set_mcr_max_rx(fe_os_mac(dev), length);
        fe_os_set_mtu(dev, mtu);
        notify_mtu(&e);
    }
    0
}

/// A transition must cover every active port: DMA direction is shared.
pub(crate) fn pause(e: &Engine<'_>) -> u8 {
    // SAFETY: RTNL serializes all ports and ring transitions.
    unsafe {
        let active = fe_os_active(e.raw);
        for (id, dev) in e.ports() {
            if active & (1 << id) != 0 { mtk_stop(dev); }
        }
        active
    }
}

pub(crate) fn resume(e: &Engine<'_>, mask: u8, force_down: bool) {
    // SAFETY: RTNL held. dev_close can re-enter mtk_stop after a failed open;
    // the per-port success mask protects against a second destructive stop.
    unsafe {
        for (id, dev) in e.ports() {
            if mask & (1 << id) != 0 && (force_down || mtk_open(dev) != 0) {
                fe_os_failed_restart(e.raw, dev);
                dev_close(dev);
            }
        }
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_xdp(dev: Ptr, request: Ptr) -> i32 {
    // SAFETY: ndo_bpf holds RTNL. RCU publication transfers one BPF reference
    // to the engine on success. A rejected update leaves it with the caller.
    unsafe {
        let e = Engine::borrow(fe_os_hw(dev));
        let mut next = null_mut();
        if !fe_os_xdp_request(request, &mut next) { return -22; }
        let mac = fe_os_mac(dev);
        if next.is_null() {
            // dev_xdp_uninstall() and bpf_xdp_link_release() can discard
            // their bookkeeping even after an error. Detach must not be
            // fallible. BIDIRECTIONAL is valid for an RX-only pool; keep
            // using its recorded direction until its ordinary last close.
            let old = fe_os_xdp_exchange(mac, null_mut());
            if !old.is_null() { bpf_prog_put(old); }
            return 0;
        }
        let lro = fe_os_hwlro(e.raw);
        if lro || max_mtu(&e) + ETH_OVERHEAD > fe_os_xdp_limit() {
            fe_os_xdp_reject(request, lro);
            return -95;
        }
        if !dma::mtk_page_pool_enabled(e.raw) { return -95; }
        // Only published traffic on a FROM_DEVICE pool requires remapping.
        // An existing XDP owner or a prior detach may have done it already.
        let restart = if fe_os_active(e.raw) != 0 && !fe_os_xdp_ready(e.raw) {
            pause(&e)
        } else { 0 };
        let old = fe_os_xdp_exchange(mac, next);
        for (id, target) in e.ports() {
            if restart & (1 << id) == 0 { continue; }
            let rc = mtk_open(target);
            if rc != 0 {
                pause(&e);
                fe_os_xdp_exchange(mac, old);
                resume(&e, restart, false);
                return rc;
            }
        }
        if !old.is_null() { bpf_prog_put(old); }
    }
    0
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_eth_set_dma_device(raw: Ptr, device: Ptr) {
    // SAFETY: WED binds or unbinds a live provider; the caller owns a device
    // reference, extended below until all DMA against that domain has ended.
    unsafe {
        rtnl_lock();
        let e = Engine::borrow(raw);
        let mut restart = 0;
        for (id, dev) in e.ports() {
            if fe_os_up(dev) { restart |= 1 << id; }
        }
        fe_os_close_bundle(raw, restart);
        fe_os_domain_request(raw, device);
        if reap(&e) {
            fe_os_domain_commit(raw);
            for (id, dev) in e.ports() {
                if restart & (1 << id) != 0 && dev_open(dev, null_mut()) != 0 {
                    fe_os_failed_restart(raw, dev);
                }
            }
        }
        rtnl_unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_installed_ppe_indices_can_be_selected() {
        for count in 0..=u8::MAX {
            for mac in 0..3 {
                let expected = match (mac, count) {
                    (1, 2..) => 1,
                    (2, 3..) => 2,
                    _ => 0,
                };
                assert_eq!(port_index(mac, count), expected);
            }
        }
    }
}
