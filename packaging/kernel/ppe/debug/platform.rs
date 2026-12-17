// SPDX-License-Identifier: GPL-2.0-only
//! Kernel seq_file and flow-lock boundary. Linux owns all pointer lifetimes.

use super::{Link, Row, Totals};
use core::ffi::{CStr, c_char, c_void};

unsafe extern "C" {
    fn ppe_debug_lock(ppe: *mut c_void, index: u16) -> u32;
    fn ppe_debug_read(ppe: *mut c_void, index: u16, words: *mut u32, totals: *mut Totals);
    fn ppe_flows_unlock(ppe: *mut c_void);
    fn ppe_debug_full(seq: *mut c_void) -> bool;
    fn seq_printf(seq: *mut c_void, fmt: *const c_char, ...);
}

// Only constructed within the proxy-protected show callback below.
pub(super) struct Dump(*mut c_void);

impl Dump {
    pub(super) fn header(&self, index: u16, state: &CStr, kind: &CStr) {
        // SAFETY: seq_printf consumes a promoted integer and two live C strings.
        unsafe {
            seq_printf(
                self.0,
                c"%05x %s %7s orig=".as_ptr(),
                u32::from(index),
                state.as_ptr(),
                kind.as_ptr(),
            );
        }
    }

    pub(super) fn new_tuple(&self) {
        // SAFETY: the format has no specifiers and seq_file is live.
        unsafe { seq_printf(self.0, c" new=".as_ptr()) };
    }

    pub(super) fn unknown(&self) {
        // SAFETY: Linux %pI4h on a null pointer emits this literal.
        unsafe { seq_printf(self.0, c"(null)->(null)".as_ptr()) };
    }

    pub(super) fn ipv4(&self, src: u32, dst: u32, ports: Option<u32>) {
        // SAFETY: %pI4h borrows four bytes in host order until seq_printf returns.
        unsafe {
            match ports {
                Some(p) => seq_printf(
                    self.0,
                    c"%pI4h:%d->%pI4h:%d".as_ptr(),
                    &src,
                    (p >> 16) as i32,
                    &dst,
                    i32::from(p as u16),
                ),
                None => seq_printf(self.0, c"%pI4h->%pI4h".as_ptr(), &src, &dst),
            }
        }
    }

    pub(super) fn ipv6(&self, src: [u32; 4], dst: [u32; 4], ports: Option<u32>) {
        let src = src.map(u32::to_be);
        let dst = dst.map(u32::to_be);
        // SAFETY: %pI6 borrows the two network-order 16-byte arrays synchronously.
        unsafe {
            match ports {
                Some(p) => seq_printf(
                    self.0,
                    c"%pI6:%d->%pI6:%d".as_ptr(),
                    src.as_ptr(),
                    (p >> 16) as i32,
                    dst.as_ptr(),
                    i32::from(p as u16),
                ),
                None => seq_printf(self.0, c"%pI6->%pI6".as_ptr(), src.as_ptr(), dst.as_ptr()),
            }
        }
    }

    pub(super) fn tail(&self, ib1: u32, link: &Link, totals: &Totals) {
        // SAFETY: %pM consumes exactly six bytes. All %x/%d arguments use
        // 32-bit promotions and %llu uses the AArch64 unsigned 64-bit ABI.
        unsafe {
            seq_printf(
                self.0,
                c" eth=%pM->%pM etype=%04x vlan=%d,%d ib1=%08x ib2=%08x packets=%llu bytes=%llu
"
                .as_ptr(),
                link.src.as_ptr(),
                link.dst.as_ptr(),
                u32::from(link.etype),
                i32::from(link.vlan1),
                i32::from(link.vlan2),
                ib1,
                link.ib2,
                totals.packets,
                totals.bytes,
            );
        }
    }
}

/// # Safety
/// Called by the full debugfs proxy with its exclusive seq_file and pinned PPE.
/// The table contains 16,384 slots of at least 80 bytes until removal completes.
#[unsafe(no_mangle)]
unsafe extern "C" fn ppe_debug_show(
    seq: *mut c_void,
    ppe: *mut c_void,
    version: u8,
    bound_only: bool,
) -> i32 {
    let dump = Dump(seq);
    let mut row = Row::default();
    let mut full = false;
    for index in 0..16384 {
        // SAFETY: index is below MTK_PPE_ENTRIES. All paths drop the flow
        // lock before formatting. No references into shared state escape.
        let visible = unsafe {
            row.foe.0[0] = ppe_debug_lock(ppe, index);
            let visible = row.visible(bound_only);
            if visible {
                // single_open may replay the whole scan on overflow. Preserve
                // the read-to-clear MIB sequence even when discarding output.
                let words = if full {
                    core::ptr::null_mut()
                } else {
                    row.foe.0.as_mut_ptr()
                };
                ppe_debug_read(ppe, index, words, &mut row.totals);
            }
            ppe_flows_unlock(ppe);
            visible
        };
        if visible && !full {
            row.show(&dump, index, version);
            // SAFETY: the same seq_file remains exclusive through this callback.
            full = unsafe { ppe_debug_full(seq) };
        }
    }
    0
}
