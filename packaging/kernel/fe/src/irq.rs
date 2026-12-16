// SPDX-License-Identifier: GPL-2.0-only
//! FE interrupt domains and polling. A masked direction is rearmed only
//! after Linux relinquishes it and only while the shared engine is running.

use crate::board::{Engine, fe_os_hw};
use crate::Ptr;

unsafe extern "C" {
    fn fe_os_irq_owner(napi: Ptr, tx: bool) -> Ptr;
    fn fe_os_irq_napi(eth: Ptr, tx: bool) -> Ptr;
    fn fe_os_irq_event(eth: Ptr, tx: bool);
    fn fe_os_irq_mask(eth: Ptr, tx: bool, reg: u32, bits: u32, enable: bool);
    fn fe_os_irq_running(eth: Ptr, running: bool);
    fn fe_os_irq_log(eth: Ptr, tx: bool, done: i32, status: u32, mask: u32);
    fn fe_os_irq_complete(napi: Ptr, done: i32) -> bool;
    fn fe_os_irq_poll_enter();
    fn fe_os_irq_poll_exit();
    fn fe_os_irq_drain();
    fn fe_os_irq_flush_dim(eth: Ptr, tx: bool);
    fn fe_os_irq_dim_owner(work: Ptr, tx: bool) -> Ptr;
    fn fe_os_irq_moderation(eth: Ptr, tx: bool, usec: &mut u32, packets: &mut u32);
    fn fe_os_irq_dim_lock(eth: Ptr);
    fn fe_os_irq_dim_unlock(eth: Ptr, tx: bool);
    fn napi_schedule_prep(napi: Ptr) -> bool;
    fn __napi_schedule(napi: Ptr);
    fn napi_enable(napi: Ptr);
    fn napi_disable(napi: Ptr);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction { Tx, Rx }

use Direction::{Rx, Tx};

pub(crate) const TX_DONE: u32 = 1 << 28;
const STATUS2: u32 = 8;
const COUNTERS_ALMOST_FULL: u32 = 3 << 28;

struct Line {
    tx: bool,
    done: u32,
    status: u32,
    mask: u32,
}

impl Line {
    fn new(e: &Engine<'_>, direction: Direction) -> Self {
        match direction {
            Tx => Self { tx: true, done: TX_DONE, status: e.regs.tx_status, mask: e.regs.tx_mask },
            Rx => Self { tx: false, done: e.soc.rx_done, status: e.regs.rx_status, mask: e.regs.rx_mask },
        }
    }

    fn set(&self, e: &Engine<'_>, enable: bool) {
        // SAFETY: the matching per-direction IRQ lock covers this RMW.
        unsafe { fe_os_irq_mask(e.raw, self.tx, self.mask, self.done, enable) }
    }

    fn pending(&self, e: &Engine<'_>) -> bool {
        e.read(self.status) & self.done != 0
    }

    fn schedule(&self, e: &Engine<'_>) {
        // SAFETY: NAPI is installed before requesting the interrupt and
        // deleted only after removal of all handlers and final poll drain.
        unsafe {
            fe_os_irq_event(e.raw, self.tx);
            let napi = fe_os_irq_napi(e.raw, self.tx);
            if napi_schedule_prep(napi) {
                self.set(e, false);
                __napi_schedule(napi);
            }
        }
    }
}

pub(crate) fn mask_all(e: &Engine<'_>) {
    for direction in [Tx, Rx] {
        let line = Line::new(e, direction);
        // SAFETY: exclusive hardware setup/reset, both locks already initialized.
        unsafe { fe_os_irq_mask(e.raw, line.tx, line.mask, u32::MAX, false) }
    }
}

pub(crate) fn start(e: &Engine<'_>) {
    // SAFETY: first open under RTNL, both NAPI instances registered and disabled.
    unsafe {
        for tx in [true, false] { napi_enable(fe_os_irq_napi(e.raw, tx)); }
        fe_os_irq_running(e.raw, true);
    }
    for d in [Tx, Rx] { Line::new(e, d).set(e, true); }
}

pub(crate) fn stop(e: &Engine<'_>) {
    // SAFETY: last close under RTNL. The poll's RCU section covers the
    // post-napi_complete_done mask operation that napi_disable cannot join.
    unsafe {
        fe_os_irq_running(e.raw, false);
        for d in [Tx, Rx] { Line::new(e, d).set(e, false); }
        for tx in [true, false] { napi_disable(fe_os_irq_napi(e.raw, tx)); }
        fe_os_irq_drain();
        for tx in [false, true] { fe_os_irq_flush_dim(e.raw, tx); }
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_handle_irq_rx(_: i32, raw: Ptr) -> i32 {
    // SAFETY: devm_request_irq's registered callback context.
    let e = unsafe { Engine::borrow(raw) };
    Line::new(&e, Rx).schedule(&e);
    1
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_handle_irq_tx(_: i32, raw: Ptr) -> i32 {
    // SAFETY: as for RX.
    let e = unsafe { Engine::borrow(raw) };
    Line::new(&e, Tx).schedule(&e);
    1
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_handle_irq(_: i32, raw: Ptr) -> i32 {
    // SAFETY: both directions share this registered legacy interrupt.
    let e = unsafe { Engine::borrow(raw) };
    for d in [Rx, Tx] {
        let line = Line::new(&e, d);
        if e.read(line.mask) & line.done != 0 && line.pending(&e) {
            line.schedule(&e);
        }
    }
    1
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_poll_controller(dev: Ptr) {
    // SAFETY: netpoll holds a live net_device tied to these NAPI instances.
    let e = unsafe { Engine::borrow(fe_os_hw(dev)) };
    for d in [Tx, Rx] { Line::new(&e, d).set(&e, false); }
    Line::new(&e, Rx).schedule(&e);
    for d in [Tx, Rx] { Line::new(&e, d).set(&e, true); }
}

unsafe fn poll(napi: Ptr, budget: i32, direction: Direction) -> i32 {
    if budget <= 0 { return 0; }
    // SAFETY: invoked from the corresponding registered poll callback; only
    // one poll owns this direction. Linux can reclaim that ownership exactly
    // once, at completion, unless we explicitly request another poll.
    unsafe {
        let e = Engine::borrow(fe_os_irq_owner(napi, direction == Tx));
        let line = Line::new(&e, direction);
        if (direction == Rx || e.soc.qdma()) && e.read(STATUS2) & COUNTERS_ALMOST_FULL != 0 {
            crate::stats::mtk_stats_update(e.raw);
            e.write(STATUS2, COUNTERS_ALMOST_FULL);
        }
        let mut total = 0;
        loop {
            e.write(line.status, line.done);
            let n = match direction {
                Tx => crate::tx::mtk_poll_tx(e.raw, budget),
                Rx => crate::rx::mtk_poll_rx(napi, budget - total, e.raw),
            };
            total += n;
            fe_os_irq_log(e.raw, line.tx, n, line.status, line.mask);
            if total >= budget { return budget; }
            if !line.pending(&e) { break; }
            // Recheck RX while making progress. A sticky status with no
            // completed descriptor yields to the next NAPI turn instead
            // of spinning indefinitely inside this callback.
            if direction == Tx || n == 0 { return budget; }
        }
        fe_os_irq_poll_enter();
        if fe_os_irq_complete(napi, total) {
            line.set(&e, true);
        }
        fe_os_irq_poll_exit();
        total
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_napi_tx(napi: Ptr, budget: i32) -> i32 {
    // SAFETY: the TX poll function is installed on tx_napi only.
    unsafe { poll(napi, budget, Tx) }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_napi_rx(napi: Ptr, budget: i32) -> i32 {
    // SAFETY: the RX poll function is installed on rx_napi only.
    unsafe { poll(napi, budget, Rx) }
}

fn moderation(prior: u32, tx: bool, usec: u32, packets: u32) -> u32 {
    // Each half has an enable bit, a seven-bit packet threshold and an
    // eight-bit delay count in 20 µs ticks. Keep the opposite half intact.
    let shift = if tx { 16 } else { 0 };
    let half = 0x8000 | (packets.min(127) << 8) | usec.div_ceil(20).min(255);
    (prior & !(0xffff << shift)) | (half << shift)
}

fn tune(e: &Engine<'_>, tx: bool) {
    let (mut usec, mut packets) = (0, 0);
    // SAFETY: cold init before publication or a live DIM worker. The lock
    // serializes both half-writes across PDMA/QDMA. No allocation or sleeps.
    unsafe {
        fe_os_irq_moderation(e.raw, tx, &mut usec, &mut packets);
        fe_os_irq_dim_lock(e.raw);
        let value = moderation(e.read(e.regs.pdma_delay), tx, usec, packets);
        e.write(e.regs.pdma_delay, value);
        if e.soc.qdma() { e.write(e.regs.qdma_delay, value); }
        fe_os_irq_dim_unlock(e.raw, tx);
    }
}

pub(crate) fn initialize(e: &Engine<'_>) {
    tune(e, false);
    tune(e, true);
    mask_all(e);
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_dim_rx(work: Ptr) {
    // SAFETY: work is the registered rx_dim.work field.
    tune(&unsafe { Engine::borrow(fe_os_irq_dim_owner(work, false)) }, false);
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_dim_tx(work: Ptr) {
    // SAFETY: work is the registered tx_dim.work field.
    tune(&unsafe { Engine::borrow(fe_os_irq_dim_owner(work, true)) }, true);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_halves_commute_and_round_outward() {
        for usec in 0..=u16::MAX as u32 {
            for n in [0, 1, 126, 127, 128, 65535] {
                let a = moderation(0x1745_e326, false, usec, n);
                let b = moderation(0x1745_e326, true, usec, n);
                assert_eq!(a >> 16, 0x1745);
                assert_eq!(b & 0xffff, 0xe326);
                assert_eq!(a & 0xffff, b >> 16);
                assert_eq!(a & 255, ((usec + 19) / 20).min(255));
                assert_eq!((a >> 8) & 127, n.min(127));
                assert_ne!(a & 0x8000, 0);
                assert_eq!(moderation(a, true, 2500, 8), moderation(0x1745_e326, true, 2500, 8) & !0xffff | (a & 0xffff));
            }
        }
    }
}
