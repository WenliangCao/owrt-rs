// SPDX-License-Identifier: GPL-2.0-only
//! Bind the actual DMA module to a tracing kernel substitute in replay.c.
#![no_std]

use core::{ffi::c_void, marker::PhantomData};

mod dma;
#[allow(dead_code, non_snake_case)]
mod regs;

unsafe extern "C" {
    fn fixture_version(d: *mut c_void) -> u32;
    fn fixture_hw_rro(d: *mut c_void) -> bool;
    fn fixture_nrx() -> u32;
    fn record(space: u32, offset: u32, value: u32);
}

struct Device<'a>(*mut c_void, PhantomData<&'a ()>);

impl Device<'_> {
    fn raw(&self) -> *mut c_void {
        self.0
    }
    fn version(&self) -> u32 {
        // SAFETY: C owns this fixture throughout exercise().
        unsafe { fixture_version(self.0) }
    }
    fn hw_rro(&self) -> bool {
        // SAFETY: same fixture lifetime as version().
        unsafe { fixture_hw_rro(self.0) }
    }
    fn rx_ring_size(&self) -> u32 {
        // SAFETY: a process-local scalar supplied by replay.c.
        unsafe { fixture_nrx() }
    }
    fn write(&self, r: u32, v: u32) {
        trace(0, r, v);
    }
    fn wdma_write(&self, r: u32, v: u32) {
        trace(1, r, v);
    }
    fn set(&self, r: u32, v: u32) {
        trace(2, r, v);
    }
    fn clear(&self, r: u32, v: u32) {
        trace(3, r, v);
    }
}
fn trace(space: u32, r: u32, v: u32) {
    // SAFETY: the C recorder enforces the trace bound and takes scalar values.
    unsafe {
        record(space, r, v);
    }
}
fn field(mask: u32, v: u32) -> u32 {
    (v << mask.trailing_zeros()) & mask
}

/// # Safety
/// `ptr` and `regs` refer to the C fixture and emulated MMIO window, both
/// exclusively managed by the calling test until its final cleanup.
#[unsafe(no_mangle)]
unsafe extern "C" fn exercise(
    ptr: *mut c_void,
    op: u32,
    i: u32,
    regs: *mut c_void,
    reset: bool,
) -> i32 {
    let d = &Device(ptr, PhantomData);
    let result = match op {
        0 => dma::tx_buffer_alloc(d),
        1 => dma::amsdu_buffer_alloc(d),
        2 => dma::rro_alloc(d),
        3 => dma::rx_buffer_alloc(d),
        4 => dma::ensure_wdma_rx(d),
        // SAFETY: the caller supplies a fixture MMIO window.
        5 => unsafe { dma::tx_ring_setup(d, i, regs, reset) },
        // SAFETY: same condition as TX.
        6 => unsafe { dma::rx_ring_setup(d, i, regs, reset) },
        // SAFETY: same condition as TX.
        7 => unsafe { dma::txfree_ring_setup(d, regs) },
        8 => {
            dma::reset_tx_rings(d);
            dma::reset_rx_rings(d);
            Ok(())
        }
        9 => {
            dma::free_rx_buffer(d);
            Ok(())
        }
        10 => {
            dma::amsdu_free_buffer(d);
            dma::free_tx_buffer(d);
            dma::free_tx_rings(d);
            dma::free_rx_rings(d);
            Ok(())
        }
        11 => return i32::from(dma::has_rx_wdma(d, i)),
        _ => return -22,
    };
    match result {
        Ok(()) => 0,
        Err(n) => n,
    }
}
