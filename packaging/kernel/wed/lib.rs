// SPDX-License-Identifier: GPL-2.0-only
//! MediaTek WED. The Ethernet driver owns the platform, mt76 owns the
//! attachment, and the callback lends both to Rust for a single operation.
#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

mod assignment;
#[cfg(wed_debugfs)]
mod debug;
mod dma;
mod hw;
mod lifecycle;
mod offload;
mod platform;
#[allow(non_snake_case, dead_code)]
mod regs;
mod reset;
mod wo;

use core::ffi::c_void;
use platform::Device;
type Raw = *mut c_void;

fn field(mask: u32, value: u32) -> u32 {
    value.wrapping_shl(mask.trailing_zeros()) & mask
}

impl Device<'_> {
    fn available(&self) -> Result<(), i32> {
        match self.error() {
            0 => Ok(()),
            error => Err(error),
        }
    }

    fn start(&self, mask: u32) {
        if self.available().is_err() {
            return;
        }
        if let Err(error) = hw::start(self, mask) {
            self.abort_operation(error);
        }
    }

    fn abort_operation(&self, error: i32) {
        self.fail(error);
        reset::stop(self);
        // WO configuration can fail after both masks were installed.
        if self.version() >= 3 && self.rx_capable() {
            self.write(regs::MTK_WED_EXT_INT_MASK3, 0);
        }
        self.write(regs::MTK_WED_WPDMA_INT_MASK, 0);
        self.write(regs::MTK_WED_INT_MASK, 0);
        self.read(regs::MTK_WED_INT_MASK);
    }

    fn reset_dma(&self) {
        if self.error() == lifecycle::EHWPOISON {
            return;
        }
        if let Err(error) = reset::reset_dma(self) {
            self.abort_operation(error);
        } else {
            self.set_error(0);
        }
    }
}

// SAFETY contract for the ops table in bridge.c: mt76 serializes configuration,
// start, stop, reset and detach. A setup window is borrowed from the WLAN driver
// until detach. IRQ callbacks only touch live MMIO and READ_ONCE scalars. No
// Rust references into a C object or a DMA window are ever constructed.
macro_rules! callback {
    ($name:ident($d:ident $(, $arg:ident: $ty:ty)*) $(-> $result:ty)? $body:block) => {
        #[unsafe(no_mangle)]
        unsafe extern "C" fn $name(raw: Raw, $($arg:$ty),*) $(-> $result)? {
            // SAFETY: the ops table lends an attached device through this callback.
            let $d = &unsafe { Device::callback(&raw) };
            $body
        }
    };
}
callback!(wed_rs_start(d, mask: u32) { d.start(mask) });
callback!(wed_rs_stop(d) { reset::stop(d) });
callback!(wed_rs_reset_dma(d) { d.reset_dma() });
callback!(wed_rs_irq_get(d, mask: u32) -> u32 { hw::irq_get(d, mask) });
callback!(wed_rs_irq_set_mask(d, mask: u32) {
    let enabled = mask != 0 && d.error() == 0;
    hw::irq_set_mask(d, if enabled { mask } else { 0 });
    // An in-flight rearm may have sampled success just before a failed start.
    if enabled && d.error() != 0 {
        hw::irq_set_mask(d, 0);
    }
});
callback!(wed_rs_start_hw_rro(d, mask: u32, reset: bool) {
    if d.available().is_ok() { hw::start_hw_rro(d, mask, reset); }
});
callback!(wed_rs_tx_ring_setup(d, index:i32, regs:Raw, reset:bool) -> i32 {
    // SAFETY: live WLAN window as specified by the ops contract above.
    d.available().and_then(|()| unsafe { dma::tx_ring_setup(d,index as u32,regs,reset) }).err().unwrap_or(0)
});
callback!(wed_rs_rx_ring_setup(d, index:i32, regs:Raw, reset:bool) -> i32 {
    // SAFETY: live WLAN window as specified by the ops contract above.
    d.available().and_then(|()| unsafe { dma::rx_ring_setup(d,index as u32,regs,reset) }).err().unwrap_or(0)
});
callback!(wed_rs_txfree_ring_setup(d, regs:Raw) -> i32 {
    // SAFETY: mt76 retains ownership of the TX completion window.
    d.available().and_then(|()| unsafe { dma::txfree_ring_setup(d,regs) }).err().unwrap_or(0)
});
callback!(wed_rs_rro_rx_ring_setup(d, index:i32, regs:Raw) {
    if d.available().is_ok() && d.hw_rro() {
        // SAFETY: v3 reorder window supplied by the owner.
        unsafe { hw::rro_rx_ring_setup(d,index as u32,regs) }
    }
});
callback!(wed_rs_msdu_pg_rx_ring_setup(d, index:i32, regs:Raw) {
    if d.available().is_ok() && d.hw_rro() {
        // SAFETY: v3 page window supplied by the owner.
        unsafe { hw::msdu_pg_rx_ring_setup(d,index as u32,regs) }
    }
});
callback!(wed_rs_ind_rx_ring_setup(d, regs:Raw) -> i32 {
    if let Err(err) = d.available() { return err; }
    if !d.hw_rro() { return -22; }
    // SAFETY: v3 indication window supplied by the owner.
    unsafe { hw::ind_rx_ring_setup(d,regs) }
});
