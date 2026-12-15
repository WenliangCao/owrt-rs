// SPDX-License-Identifier: GPL-2.0-only
//! Attachment and flow ownership under the Linux hardware registry mutex.
use super::{Device, Raw, dma, hw, regs::*, reset};
use core::marker::PhantomData;

const ENODEV: i32 = -19;
const EOVERFLOW: i32 = -75;
const ETIMEDOUT: i32 = -110;
pub(crate) const EHWPOISON: i32 = -133;

unsafe extern "C" {
    fn wed_rs_hw_lock();
    fn wed_rs_hw_unlock();
    fn wed_linux_flow_id(dev: Raw) -> i32;
    fn wed_linux_claim(dev: Raw) -> i32;
    fn wed_linux_unclaim(dev: Raw, error: i32);
    fn wed_linux_attached(index: i32) -> Raw;
    fn wed_linux_eth_dma(dev: Raw, active: bool);
}

struct Registry;
impl Registry {
    fn lock() -> Self {
        // SAFETY: called from sleepable Linux contexts without this mutex held.
        unsafe { wed_rs_hw_lock() };
        Self
    }
    fn attached(&self, index: i32) -> Option<Device<'_>> {
        // SAFETY: the registry mutex pins the attachment until the guard drops.
        let raw = unsafe { wed_linux_attached(index) };
        (!raw.is_null()).then_some(Device(raw, PhantomData))
    }
}
impl Drop for Registry {
    fn drop(&mut self) {
        // SAFETY: one mutex acquire per guard, on the same kernel task.
        unsafe { wed_rs_hw_unlock() };
    }
}

fn release(d: &Device<'_>, programmed: bool) -> i32 {
    if programmed {
        reset::deinit(d);
        let mut idle = reset::wdma_rx_reset(d);
        idle &= reset::reset(d, MTK_WED_RESET_WED);
        if d.wo_present() {
            idle &= reset::wo_reset(d);
        }
        if d.error() == EHWPOISON {
            return EHWPOISON;
        }
        if !idle {
            d.warn(c"DMA or WO did not stop, isolating WED until reboot");
            return ETIMEDOUT;
        }
    }
    if d.flows() != 0 {
        d.disable_offload();
        d.set_flows(0);
    }
    dma::amsdu_free_buffer(d);
    dma::free_tx_buffer(d);
    dma::free_tx_rings(d);
    if d.rx_capable() {
        dma::free_rx_rings(d);
        if d.wo_present() {
            d.wo_deinit();
        }
    }
    d.syscon(false);
    // SAFETY: the registry pins the Ethernet and WED devices. Neither DMA
    // engine can still access the allocations just released.
    unsafe { wed_linux_eth_dma(d.raw(), false) };
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn wed_rs_attach(raw: Raw) -> i32 {
    let _registry = Registry::lock();
    // SAFETY: C owns raw for this operation and transferred the module ref.
    let claim = unsafe { wed_linux_claim(raw) };
    if claim != 0 {
        return claim;
    }
    let d = &Device(raw, PhantomData);
    let mut programmed = false;
    let result = (|| {
        let status = d.prepare();
        if status != 0 {
            return Err(status);
        }
        // SAFETY: attachment and all suppliers remain pinned by the registry.
        unsafe { wed_linux_eth_dma(raw, true) };
        dma::tx_buffer_alloc(d)?;
        dma::amsdu_buffer_alloc(d)?;
        if d.rx_capable() {
            dma::rro_alloc(d)?;
        }
        programmed = true;
        hw::init_early(d)?;
        if d.version() == 1 {
            d.syscon(true);
        } else {
            d.revision(d.read(MTK_WED_REV_ID));
        }
        if d.rx_capable() {
            let status = d.wo_init();
            if status != 0 {
                return Err(status);
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(error) => {
            // A poisoned WO has already detached its IRQ and callbacks. Its
            // boot result is unknown, so leave its DMA memory pinned.
            let isolation = if error == EHWPOISON {
                error
            } else {
                release(d, programmed)
            };
            // SAFETY: claimed above. Unclaim clears all pointers into mt76.
            unsafe { wed_linux_unclaim(raw, isolation) };
            error
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn wed_rs_detach(raw: Raw) {
    let _registry = Registry::lock();
    let d = &Device(raw, PhantomData);
    let error = release(d, true);
    // SAFETY: a valid attachment owns one claim, held through this callback.
    unsafe { wed_linux_unclaim(raw, error) };
}

#[unsafe(no_mangle)]
extern "C" fn mtk_wed_fe_reset() -> i32 {
    fe_reset(false)
}
#[unsafe(no_mangle)]
extern "C" fn mtk_wed_fe_reset_complete() {
    fe_reset(true);
}
fn fe_reset(complete: bool) -> i32 {
    let registry = Registry::lock();
    for index in 0..3 {
        if let Some(d) = registry.attached(index) {
            let status = d.fe_reset(complete);
            if status != 0 {
                // The caller still sends completion to release any peers
                // already waiting for the Ethernet reset to finish.
                return status;
            }
        }
    }
    0
}

// The WLAN token wait can overlap a failing SER. An abort masks the
// hardware itself. Undo a concurrent rearm that raced past that write.
fn refresh_irq(d: &Device<'_>) -> Result<(), i32> {
    d.available()?;
    hw::set_ext_int(d, true);
    d.available().inspect_err(|_| hw::set_ext_int(d, false))
}

#[unsafe(no_mangle)]
extern "C" fn mtk_wed_flow_add(index: i32) -> i32 {
    let registry = Registry::lock();
    let Some(d) = registry.attached(index) else {
        return ENODEV;
    };
    if let Err(error) = d.available() {
        return error;
    }
    // SAFETY: the registry pins a unique nonnegative binding ID. PPE stores
    // it in the existing 8-byte software flow header until rollback/destroy.
    let id = unsafe { wed_linux_flow_id(d.raw()) };
    if !d.can_offload() {
        return id;
    }
    let flows = d.flows();
    let Some(next) = flows.checked_add(1) else {
        return EOVERFLOW;
    };
    if flows == 0 {
        let result = d.enable_offload();
        if result != 0 {
            d.disable_offload();
            let _ = refresh_irq(&d);
            return if result > 0 { ETIMEDOUT } else { result };
        }
    }
    d.set_flows(next);
    if flows == 0 && let Err(error) = refresh_irq(&d) {
        d.set_flows(0);
        d.disable_offload();
        return error;
    }
    id
}

#[unsafe(no_mangle)]
extern "C" fn mtk_wed_flow_remove(id: i32) {
    let registry = Registry::lock();
    let Some(d) = registry.attached(id & 3) else {
        return;
    };
    // SAFETY: the same registry guard protects lookup and comparison.
    if unsafe { wed_linux_flow_id(d.raw()) } != id {
        return;
    }
    let flows = d.flows();
    if flows == 0 {
        return;
    }
    d.set_flows(flows - 1);
    if flows == 1 {
        d.disable_offload();
        let _ = refresh_irq(&d);
    }
}
