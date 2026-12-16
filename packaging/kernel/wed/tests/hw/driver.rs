// SPDX-License-Identifier: GPL-2.0-only
//! Host-only driver adapter. The C recorder owns all fixture storage and calls
//! this test entry point synchronously while that storage is live.
#![no_std]

use core::ffi::c_void;
use platform::Device;

#[path = "../../assignment.rs"]
mod assignment;

#[path = "../../hw/mod.rs"]
mod hw;

#[expect(
    dead_code,
    reason = "this replay only exercises the start and IRQ callbacks"
)]
#[path = "../../platform.rs"]
mod platform;

#[allow(dead_code, non_snake_case)]
mod regs {
    include!(concat!(env!("WED_FIXTURE"), "/regs.rs"));
}

fn field(mask: u32, value: u32) -> u32 {
    value.wrapping_shl(mask.trailing_zeros()) & mask
}

type Raw = *mut c_void;

unsafe extern "C" {
    fn mock_deinit(d: Raw);
    fn mock_reset(d: Raw, mask: u32) -> bool;
    fn mock_poll_busy(d: Raw, reg: u32, mask: u32) -> bool;
    fn mock_rx_buffer_alloc(d: Raw) -> i32;
    fn mock_ensure_wdma_rx(d: Raw) -> i32;
}

mod dma {
    use super::Device;
    include!(concat!(env!("WED_FIXTURE"), "/capacity.rs"));

    pub fn rx_buffer_alloc(d: &Device<'_>) -> Result<(), i32> {
        // SAFETY: Device pins the fixture and its recorded allocation result.
        match unsafe { super::mock_rx_buffer_alloc(d.raw()) } {
            0 => Ok(()),
            error => Err(error),
        }
    }

    pub fn ensure_wdma_rx(d: &Device<'_>) -> Result<(), i32> {
        // SAFETY: Both WDMA slots exist throughout the call.
        match unsafe { super::mock_ensure_wdma_rx(d.raw()) } {
            0 => Ok(()),
            error => Err(error),
        }
    }
}

mod reset {
    use super::Device;
    pub fn deinit(d: &Device<'_>) {
        // SAFETY: The fixture owns the register banks for the entire trace.
        unsafe { super::mock_deinit(d.raw()) }
    }
    pub fn reset(d: &Device<'_>, mask: u32) -> bool {
        // SAFETY: The mock records reset and returns the selected fault.
        unsafe { super::mock_reset(d.raw(), mask) }
    }
    pub fn poll_busy(d: &Device<'_>, reg: u32, mask: u32) -> bool {
        // SAFETY: The mock records the busy mask on the same live fixture.
        unsafe { super::mock_poll_busy(d.raw(), reg, mask) }
    }
}

// SAFETY: fixture.c supplies a live mtk_wed_device and, for the setup commands,
// a complete register window within its static fixture bank (or a null probe).
#[unsafe(no_mangle)]
unsafe extern "C" fn rust_hw(raw: Raw, op: u32, arg: u32, regs: Raw) -> i32 {
    // SAFETY: the fixture lends the device for this invocation only.
    let d = &unsafe { Device::callback(&raw) };
    match op {
        0 => return hw::init_early(d).err().unwrap_or(0),
        1 => return hw::start(d, arg).err().unwrap_or(0),
        2 => hw::irq_set_mask(d, arg),
        3 => return hw::irq_get(d, arg) as i32,
        4 => hw::start_hw_rro(d, arg, false),
        5 => hw::start_hw_rro(d, arg, true),
        // SAFETY: The caller retains the fixture bank for each entire case.
        6 => unsafe { hw::rro_rx_ring_setup(d, arg, regs) },
        // SAFETY: Same bank and serialization as the RRO data queue.
        7 => unsafe { hw::msdu_pg_rx_ring_setup(d, arg, regs) },
        // SAFETY: The indication queue has a full fixture window as well.
        8 => return unsafe { hw::ind_rx_ring_setup(d, regs) },
        _ => return -22,
    }
    0
}
