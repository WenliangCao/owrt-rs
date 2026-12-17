// SPDX-License-Identifier: GPL-2.0-only
//! Narrow Linux bindings. MMIO ordering, polling and sleeping use the kernel's
//! own accessors. Keep the two register banks' update semantics distinct.
use super::Raw;
use core::{
    ffi::{CStr, c_char, c_void},
    marker::PhantomData,
    ptr::NonNull,
};

/// Opaque attachment, pinned either by an ops callback or a registry guard.
/// Never create a reference to Linux's concurrently accessed device struct.
pub(crate) struct Device<'a>(NonNull<c_void>, PhantomData<&'a ()>);

impl<'a> Device<'a> {
    /// # Safety
    /// The caller owns a live attachment until the end of the borrowed
    /// callback argument. The operation must obey the mt76 locking contract.
    pub(crate) unsafe fn callback(raw: &'a Raw) -> Self {
        // SAFETY: an attached device cannot be null.
        Self(unsafe { NonNull::new_unchecked(*raw) }, PhantomData)
    }
}

unsafe extern "C" {
    fn wed_rs_hw_lock();
    fn wed_rs_hw_unlock();
    fn wed_linux_attached(index: i32) -> Raw;
}

/// Process-context lock. Keep the guard on the acquiring kernel task.
pub(crate) struct Registry(PhantomData<*mut ()>);
impl Registry {
    pub(crate) fn lock() -> Self {
        // SAFETY: called from sleepable Linux contexts without this mutex held.
        unsafe { wed_rs_hw_lock() };
        Self(PhantomData)
    }
    pub(crate) fn attached(&self, index: i32) -> Option<Device<'_>> {
        // SAFETY: the registry mutex pins the attachment until the guard drops.
        let raw = unsafe { wed_linux_attached(index) };
        NonNull::new(raw).map(|ptr| Device(ptr, PhantomData))
    }
}
impl Drop for Registry {
    fn drop(&mut self) {
        // SAFETY: one mutex acquire per guard, on the same kernel task.
        unsafe { wed_rs_hw_unlock() };
    }
}

macro_rules! accessors {
    ($($name:ident($($arg:ident: $ty:ty),*) $(-> $result:ty)?;)+) => {$(
        pub(crate) fn $name(&self, $($arg: $ty),*) $(-> $result)? {
            unsafe extern "C" {
                #[link_name = concat!("wed_linux_", stringify!($name))]
                fn call(dev: Raw, $($arg:$ty),*) $(-> $result)?;
            }
            // SAFETY: the callback pins dev and its parent. Inputs are scalar
            // offsets and values from the SoC table or validated WLAN config.
            unsafe { call(self.raw(), $($arg),*) }
        }
    )+};
}
impl Device<'_> {
    accessors! {
        version() -> u32;
        index() -> u32;
        rx_capable() -> bool;
        hw_rro() -> bool;
        set_running(enabled: bool);
        init_done() -> bool;
        set_init_done(enabled: bool);
        flows() -> u32;
        set_flows(count: u32);
        pcie() -> bool;
        read(reg: u32) -> u32;
        write(reg: u32, value: u32);
        update(reg: u32, mask: u32, value: u32);
        wdma_write(reg: u32, value: u32);
        wdma_read(reg: u32) -> u32;
        wifi_read(reg: u32) -> u32;
        wifi_write(reg: u32, value: u32);
        mirror_write(reg: u32, value: u32);
        sleep_us(min: u32, max: u32);
        time_us() -> u64;
        rx_ring_size() -> u32;
        poll(reg:u32, mask:u32, value:u32, sleep:u32, timeout:u32) -> bool;
        wdma_poll(reg:u32, mask:u32, value:u32, sleep:u32, timeout:u32) -> bool;
        wo_stop_cpu() -> bool;
        wo_present() -> bool;
        wo_init() -> i32;
        wo_deinit();
        error() -> i32;
        set_error(error:i32);
        prepare() -> i32;
        syscon(active:bool);
        revision(id:u32);
        can_offload() -> bool;
        enable_offload() -> i32;
        disable_offload();
        fe_reset(complete:bool) -> i32;
    }
    pub(crate) fn raw(&self) -> Raw {
        self.0.as_ptr()
    }
    pub(crate) fn set(&self, reg: u32, mask: u32) {
        self.update(reg, 0, mask)
    }
    pub(crate) fn clear(&self, reg: u32, mask: u32) {
        self.update(reg, mask, 0)
    }
    pub(crate) fn wdma_set(&self, reg: u32, mask: u32) {
        self.wdma_write(reg, self.wdma_read(reg) | mask)
    }
    pub(crate) fn wdma_clear(&self, reg: u32, mask: u32) {
        self.wdma_write(reg, self.wdma_read(reg) & !mask)
    }
    pub(crate) fn fail(&self, error: i32) {
        self.set_error(error);
        self.warn(c"operation failed, WED restart blocked until successful reset");
    }
    pub(crate) fn warn(&self, text: &'static CStr) {
        unsafe extern "C" {
            fn wed_linux_warn(dev: Raw, text: *const c_char);
        }
        // SAFETY: the static NUL-terminated string outlives the log call.
        unsafe { wed_linux_warn(self.raw(), text.as_ptr()) }
    }
    pub(crate) fn wo_send(&self, cmd: u32, data: &[u8], wait: bool) -> i32 {
        unsafe extern "C" {
            fn wed_linux_send(dev: Raw, cmd: u32, data: *const u8, len: i32, wait: bool) -> i32;
        }
        let Ok(len) = i32::try_from(data.len()) else {
            return -22;
        };
        // SAFETY: WO copies len bytes before returning, even without a reply.
        unsafe { wed_linux_send(self.raw(), cmd, data.as_ptr(), len, wait) }
    }
}
