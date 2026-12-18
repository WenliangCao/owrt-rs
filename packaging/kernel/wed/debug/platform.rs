// SPDX-License-Identifier: GPL-2.0-only
//! The debugfs proxy pins `hw`. The driver's mutex pins the mt76 attachment.
//! Only scalars cross this boundary, never references to device or DMA state.

use core::ffi::{CStr, c_char, c_void};

use super::{Bank, Column};

// Each pointer refers to a live C object for the duration of the callback.
unsafe extern "C" {
    fn wed_rs_hw_lock();
    fn wed_rs_hw_unlock();
    fn wed_debug_dir(hw: *mut c_void);
    fn wed_debug_add_txinfo(hw: *mut c_void);
    fn wed_debug_add_rxinfo(hw: *mut c_void);
    fn wed_debug_add_amsdu(hw: *mut c_void);
    fn wed_debug_add_rtqm(hw: *mut c_void);
    fn wed_debug_add_rro(hw: *mut c_void);
    fn wed_debug_add_memory(hw: *mut c_void);
    fn wed_debug_device(hw: *mut c_void) -> *mut c_void;
    fn wed_debug_version(hw: *mut c_void) -> u32;
    fn wed_debug_capacity(dev: *mut c_void, out: *mut Capacity);
    fn wed_debug_index(hw: *mut c_void) -> u32;
    fn wed_debug_read(hw: *mut c_void, reg: u32, val: *mut u32) -> i32;
    fn wed_debug_write(hw: *mut c_void, reg: u32, val: u32);
    fn wed_debug_wdma(dev: *mut c_void, reg: u32) -> u32;
    fn wed_debug_wpdma(dev: *mut c_void, tx: bool, n: u32, reg: u32) -> u32;
    fn wed_debug_hex(seq: *mut c_void, pad: u32, val: u32);
    fn seq_write(seq: *mut c_void, data: *const c_void, len: usize) -> i32;
    fn seq_put_decimal_ull(seq: *mut c_void, delimiter: *const c_char, number: u64);
}

/// # Safety
/// Called once under `hw_lock`. The caller keeps `hw`, its regmap and MMIO
/// alive through `debugfs_remove`, which must run outside `hw_lock`.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_wed_hw_add_debugfs(hw: *mut c_void) {
    // SAFETY: the registration contract covers every entry under this directory.
    unsafe {
        wed_debug_dir(hw);
        wed_debug_add_txinfo(hw);
        let version = wed_debug_version(hw);
        if version != 1 {
            wed_debug_add_rxinfo(hw);
        }
        if version > 2 {
            wed_debug_add_amsdu(hw);
            wed_debug_add_rtqm(hw);
            wed_debug_add_rro(hw);
        }
        wed_debug_add_memory(hw);
    }
}

/// # Safety
/// `DEFINE_DEBUGFS_ATTRIBUTE` pins `hw` and provides writable `val`.
#[unsafe(no_mangle)]
unsafe extern "C" fn wed_debug_reg_get(hw: *mut c_void, val: *mut u64) -> i32 {
    let mut word = 0;
    // SAFETY: each access is protected by the debugfs attribute proxy.
    unsafe {
        let ret = wed_debug_read(hw, wed_debug_index(hw), &mut word);
        if ret == 0 {
            val.write(u64::from(word));
        }
        ret
    }
}

/// # Safety
/// As for `wed_debug_reg_get`, `hw` remains pinned during the write.
#[unsafe(no_mangle)]
unsafe extern "C" fn wed_debug_reg_set(hw: *mut c_void, val: u64) -> i32 {
    // SAFETY: debugfs pins the regmap owner. The original interface writes
    // the low word and acknowledges even a failed regmap_write.
    unsafe { wed_debug_write(hw, wed_debug_index(hw), val as u32) };
    0
}

#[derive(Default)]
#[repr(C)]
pub(super) struct Ring {
    pub slots: u32,
    pub stride: u32,
}

#[derive(Default)]
#[repr(C)]
pub(super) struct Capacity {
    pub running: u32,
    pub tx_token_start: u32,
    pub tx_tokens: u32,
    pub rx_init_tail: u32,
    pub rx_packet_bytes: u32,
    pub wo_tx_mapped: u32,
    pub wo_tx_peak: u32,
    pub tx_bm: Ring,
    pub rx_bm: Ring,
    pub rro_bm: Ring,
    pub rro: Ring,
    pub tx: [Ring; 2],
    pub rx: [Ring; 2],
    pub wdma_tx: [Ring; 2],
    pub wdma_rx: [Ring; 2],
}

const _: () = assert!(size_of::<Capacity>() == 31 * 4);

// Never constructed outside show(). The borrow passed to each formatter cannot
// escape, and raw pointers keep the wrapper confined to the calling thread.
pub(super) struct Dump {
    seq: *mut c_void,
    hw: *mut c_void,
    dev: *mut c_void,
}

impl Dump {
    pub(super) fn version(&self) -> u32 {
        // SAFETY: hw is pinned, version is immutable after registration.
        unsafe { wed_debug_version(self.hw) }
    }

    pub(super) fn capacity(&self) -> Capacity {
        let mut out = Capacity::default();
        // SAFETY: no descriptor pointer is followed. C copies only scalar
        // fields into the matching repr(C) object while detach is excluded.
        unsafe { wed_debug_capacity(self.dev, &mut out) };
        out
    }

    pub(super) fn read(&self, reg: u32) -> Result<u32, i32> {
        let mut value = 0;
        // SAFETY: regmap handles the offset. `value` is writable for the call.
        match unsafe { wed_debug_read(self.hw, reg, &mut value) } {
            0 => Ok(value),
            err => Err(err),
        }
    }

    pub(super) fn wdma_global(&self) -> u32 {
        // SAFETY: fixed register inside MTK's WDMA aperture on all versions.
        unsafe { wed_debug_wdma(self.dev, crate::regs::MTK_WDMA_GLO_CFG) }
    }

    pub(super) fn ring_word(&self, bank: Bank, col: Column) -> Result<u32, i32> {
        let offset = col as u32;
        match bank {
            Bank::Wed(base) => self.read(base.wrapping_add(offset)),
            Bank::WdmaTx(q) | Bank::WdmaRx(q) => {
                let base = if matches!(bank, Bank::WdmaTx(_)) {
                    crate::regs::MTK_WDMA_RING_TX(q as u32)
                } else {
                    crate::regs::MTK_WDMA_RING_RX(q as u32)
                };
                // SAFETY: Queue and Column restrict access to the two 16-byte
                // ring windows in each direction of the pinned WDMA bank.
                Ok(unsafe { wed_debug_wdma(self.dev, base + offset) })
            }
            Bank::WifiTx(q) | Bank::WifiRx(q) => {
                let tx = matches!(bank, Bank::WifiTx(_));
                // SAFETY: q is 0 or 1. The attached WLAN owns each live
                // 16-byte MMIO window until detach. C snapshots the pointer
                // once and returns zero for unbound queues.
                Ok(unsafe { wed_debug_wpdma(self.dev, tx, q as u32, offset) })
            }
        }
    }

    pub(super) fn text(&self, text: &str) {
        // SAFETY: seq_write copies the complete borrowed slice synchronously.
        // On overflow seq_file grows the buffer and repeats the show call.
        unsafe { seq_write(self.seq, text.as_ptr().cast(), text.len()) };
    }

    pub(super) fn hex(&self, pad: u32, value: u32) {
        // SAFETY: seq_file is exclusive to this show invocation.
        unsafe { wed_debug_hex(self.seq, pad, value) };
    }

    pub(super) fn number(&self, delimiter: &'static CStr, n: u64) {
        // SAFETY: the separator is a static C string, seq_file is live.
        unsafe { seq_put_decimal_ull(self.seq, delimiter.as_ptr(), n) };
    }
}

/// # Safety
/// `seq` and `hw` are supplied and pinned by a full-proxy debugfs show callback.
unsafe fn show(seq: *mut c_void, hw: *mut c_void, render: fn(&Dump) -> Result<(), i32>) -> i32 {
    // SAFETY: mutex taken in process context, never nested in this callback.
    // Both attach and detach hold it. Never let dev outlive this critical section.
    unsafe { wed_rs_hw_lock() };
    // SAFETY: hw is pinned by debugfs, and attachment changes are now excluded.
    let dev = unsafe { wed_debug_device(hw) };
    let status = if dev.is_null() {
        0
    } else {
        render(&Dump { seq, hw, dev }).err().unwrap_or(0)
    };
    // SAFETY: balanced on all return paths, after the last device access.
    unsafe { wed_rs_hw_unlock() };
    status
}

macro_rules! callback {
    ($symbol:ident, $render:ident) => {
        /// # Safety
        /// Called exclusively by the matching `WED_SEQ` proxy in bridge.c.
        #[unsafe(no_mangle)]
        unsafe extern "C" fn $symbol(seq: *mut c_void, hw: *mut c_void) -> i32 {
            // SAFETY: the proxy supplies the pinned seq_file and its private hw.
            unsafe { show(seq, hw, Dump::$render) }
        }
    };
}
callback!(wed_debug_txinfo, txinfo);
callback!(wed_debug_rxinfo, rxinfo);
callback!(wed_debug_amsdu, amsdu);
callback!(wed_debug_rtqm, rtqm);
callback!(wed_debug_rro, rro);
callback!(wed_debug_memory, memory);
